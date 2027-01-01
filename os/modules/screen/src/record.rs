//! ЗАПИСЬ ОКНА: из чего состоит то, что программа в нём нарисовала. Лежит в памяти платы, где её много, а не в памяти Tang, где всего
//! 8 МБ. По записи окно можно нарисовать заново, поэтому свою картинку в памяти Tang оно может отдать другим.
//!
//! **Части.** Запись — список частей по порядку: следующие лежат поверх прежних. Части бывают трёх видов: место одного цвета, готовые
//! точки и всё остальное (надписи, фигуры, контуры) — его помним так, как прислала программа.
//!
//! **Почему запись не растёт.** Цвет и готовые точки закрывают своё место целиком. Что лежало под ними раньше, больше не увидеть:
//! прежние части мы обрезаем, а закрытые целиком выбрасываем. Соседние полосы одного цвета срастаются в одну. Поэтому в записи всегда
//! столько частей, сколько их видно, а не столько, сколько было шагов. Без этого столбики спектра в «Музыке», две тысячи полосок в
//! секунду, за полминуты оставляли в записи больше тысячи обрывков, и каждая новая полоска перебирала их все: служба экрана работает
//! раньше программ, и музыке не хватало процессора.
use crate::{
    commands::Commands,
    rect::Rect,
    steps::{self, Step},
};
use core::cell::RefCell;
use os::alloc::vec::Vec;

/// Больше этого запись одного окна не растёт, байтов: картинка во весь экран и всё, что вокруг неё.
const MOST: usize = 3 << 20;
/// Полосы готовых точек срастаются, пока вместе они не больше этого, слов: большие куски картинки пришлось бы долго переписывать.
const JOINT: usize = 1024;

enum Body {
    /// Один цвет, 0xRRGGBB.
    Color(u32),
    /// Готовые точки: строка за строкой, по две точки в слове, каждая строка — целое число слов.
    Points(Vec<u32>),
    /// Шаг, как его прислала программа. `ready` — он же командами ускорителя для окна, которое стоит в этом месте экрана: считать
    /// буквы и контуры каждый раз заново долго.
    Other { bytes: Vec<u8>, ready: RefCell<Ready> },
}
#[derive(Default)]
struct Ready {
    at: (i32, i32),
    words: Vec<u32>,
}
struct Part {
    /// Место в окне. У надписей и фигур — та его доля, которую ещё видно: остальное закрыли сверху.
    place: Rect,
    body: Body,
    /// Программа рисовала это внутри SCREEN_CLIP: за краями `place` рисовать нельзя.
    tight: bool,
}

/// Слов в строке из стольких точек.
fn stride(width: i32) -> usize {
    (width as usize).div_ceil(2)
}

impl Part {
    fn size(&self) -> usize {
        size_of::<Part>()
            + match &self.body {
                Body::Color(_) => 0,
                Body::Points(words) => words.len() * 4,
                Body::Other { bytes, .. } => bytes.len(),
            }
    }
    /// Закрывает своё место целиком.
    fn solid(&self) -> bool {
        !matches!(self.body, Body::Other { .. })
    }
    /// Оставить только эти свои строки или, у цвета, любое место внутри.
    fn crop(&mut self, to: Rect) {
        if let Body::Points(words) = &mut self.body {
            let line = stride(self.place.width());
            words.truncate((to.y1 - self.place.y0) as usize * line);
            words.drain(..(to.y0 - self.place.y0) as usize * line);
        }
        self.place = to;
    }
    /// Место `by` сейчас закроют. Обрезать себя; ответ — осталось ли что-нибудь. Закрыли середину — второй кусок уходит в `second`.
    fn yields(&mut self, by: &Rect, second: &mut Option<Part>) -> bool {
        let (whole, gone) = (self.place, self.place.cut(by));
        if gone.empty() {
            return true;
        }
        if gone == whole {
            return false;
        }
        // Надпись или фигуру резать нечем: рисуется она всегда целиком, а лишнее закрывают следующие части. Зато можно помнить, сколько её
        // ещё видно. Полоску времени программа кладёт на новый фон, а фон приходит полосами по нескольку строк: ни одна не закрывает
        // прежнюю полоску целиком, вместе — закрывают. Без этого счёта прежние полоски оставались в записи навсегда, по четыре в секунду.
        if !self.solid() {
            let row = (gone.x0, gone.x1) == (whole.x0, whole.x1);
            let column = (gone.y0, gone.y1) == (whole.y0, whole.y1);
            self.place = match gone {
                _ if row && gone.y0 == whole.y0 => Rect { y0: gone.y1, ..whole },
                _ if row && gone.y1 == whole.y1 => Rect { y1: gone.y0, ..whole },
                _ if column && gone.x0 == whole.x0 => Rect { x0: gone.x1, ..whole },
                _ if column && gone.x1 == whole.x1 => Rect { x1: gone.x0, ..whole },
                _ => whole, // закрыли середину или угол: осталось бы не прямоугольник
            };
            return true;
        }
        let pieces = if (gone.x0, gone.x1) == (whole.x0, whole.x1) {
            [Rect { y1: gone.y0, ..whole }, Rect { y0: gone.y1, ..whole }]
        } else if matches!(self.body, Body::Color(_)) && (gone.y0, gone.y1) == (whole.y0, whole.y1) {
            [Rect { x1: gone.x0, ..whole }, Rect { x0: gone.x1, ..whole }]
        } else {
            return true; // остался бы не прямоугольник: пусть лежит целиком, лишнее всё равно закрыто
        };
        match pieces {
            [first, rest] if rest.empty() => self.crop(first),
            [first, rest] if first.empty() => self.crop(rest),
            [first, rest] => {
                let body = match &self.body {
                    Body::Color(color) => Body::Color(*color),
                    Body::Points(words) => Body::Points(words[(rest.y0 - whole.y0) as usize * stride(whole.width())..].to_vec()),
                    Body::Other { .. } => return true,
                };
                *second = Some(Part { place: rest, body, tight: false });
                self.crop(first);
            }
        }
        true
    }
    /// Вместе с этой частью получился бы один прямоугольник того же вида.
    fn fits(&self, other: &Part) -> bool {
        let (a, b) = (&self.place, &other.place);
        let stacked = (a.x0, a.x1) == (b.x0, b.x1) && (a.y1 == b.y0 || b.y1 == a.y0);
        match (&self.body, &other.body) {
            (Body::Color(one), Body::Color(two)) => one == two && (stacked || (a.y0, a.y1) == (b.y0, b.y1) && (a.x1 == b.x0 || b.x1 == a.x0)),
            (Body::Points(one), Body::Points(two)) => stacked && one.len() + two.len() <= JOINT,
            _ => false,
        }
    }
    /// Срастись с частью, которая подходит.
    fn join(&mut self, other: Part) {
        let (a, b) = (self.place, other.place);
        if let (Body::Points(here), Body::Points(mut there)) = (&mut self.body, other.body) {
            if a.y0 < b.y0 {
                here.extend_from_slice(&there);
            } else {
                there.extend_from_slice(here);
                *here = there;
            }
        }
        self.place = Rect::new(a.x0.min(b.x0), a.y0.min(b.y0), a.x1.max(b.x1), a.y1.max(b.y1));
    }
    /// Нарисовать для окна, которое стоит в `at`. `seen` — какое место экрана устарело: готовые точки за его краями не посылаем.
    fn draw(&self, to: &mut Commands, at: (i32, i32), seen: &Rect) {
        let place = self.place.moved(at.0, at.1);
        let part = place.cut(seen);
        if part.empty() {
            return;
        }
        match &self.body {
            Body::Color(color) => to.fill(&part, *color),
            Body::Points(words) => {
                to.upload(&part);
                let (line, left, wide) = (stride(place.width()), (part.x0 - place.x0) as usize, stride(part.width()));
                for row in words.chunks_exact(line).skip((part.y0 - place.y0) as usize).take(part.height() as usize) {
                    let row = &row[left / 2..];
                    if left.is_multiple_of(2) {
                        to.0.extend_from_slice(&row[..wide]);
                    } else {
                        // Место начинается со второй точки слова: пары точек собираем из соседних слов.
                        to.0.extend((0..wide).map(|i| row[i] >> 16 | row.get(i + 1).map_or(0, |next| next << 16)));
                    }
                }
            }
            Body::Other { bytes, ready } => {
                let ready = &mut *ready.borrow_mut();
                if ready.at != at || ready.words.is_empty() {
                    let mut fresh = Commands(core::mem::take(&mut ready.words));
                    fresh.0.clear();
                    for step in steps::read(bytes, None).unwrap_or_default() {
                        step.draw(&mut fresh, at.0, at.1);
                    }
                    *ready = Ready { at, words: fresh.0 };
                }
                if self.tight {
                    to.clip(&part);
                }
                to.0.extend_from_slice(&ready.words);
                if self.tight {
                    to.clip(seen);
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Record {
    parts: Vec<Part>,
    size: usize,
    /// Запись выросла сверх меры и брошена: такое окно без своей картинки себя не нарисует и памяти не отдаёт. Вернётся, когда
    /// программа закрасит окно целиком.
    lost: bool,
}
impl Record {
    /// У фильма меняются небольшие прямоугольники внутри уже записанной полосы.
    /// Поправим их на месте. Иначе на каждый блок оставалась бы ещё одна часть
    /// поверх прежних точек, и запись росла бы с каждым кадром.
    fn patch_pixels(&mut self, step: &Step, place: Rect) -> bool {
        if !matches!(step, Step::Pixels { .. } | Step::Fill { .. }) {
            return false;
        }
        let Some(part) = self.parts.iter_mut().rev().find(|p| !p.place.cut(&place).empty()) else { return false };
        if part.place.cut(&place) != place {
            return false; // сверху лежит что-то ещё или поправка заходит на соседнюю полосу
        }
        let Body::Points(words) = &mut part.body else { return false };
        let line = stride(part.place.width()) * 4;
        let start = (place.y0 - part.place.y0) as usize * line + (place.x0 - part.place.x0) as usize * 2;
        let wide = place.width() as usize * 2;
        let pitch = stride(place.width()) * 4;
        let bytes = os::bytes_of_mut(words);
        for i in 0..place.height() as usize {
            let shift = start + i * line;
            let row = &mut bytes[shift..shift + wide];
            match *step {
                Step::Pixels { points, .. } => row.copy_from_slice(&points[i * pitch..i * pitch + wide]),
                Step::Fill { color, .. } => {
                    let value = ((color >> 8 & 0xF800 | color >> 5 & 0x07E0 | color >> 3 & 31) as u16).to_le_bytes();
                    row.chunks_exact_mut(2).for_each(|p| p.copy_from_slice(&value));
                }
                _ => unreachable!(),
            }
        }
        true
    }

    pub fn lost(&self) -> bool {
        self.lost
    }
    /// У окна остаётся картинка в Tang. Ради мелких записей закреплять её там не стоит.
    pub fn trim(&mut self) {
        if self.size >= 512 * 1024 {
            self.give_up();
        }
    }
    /// Запомнить шаг. `only` — картинки у окна сейчас нет, и кроме записи его рисунка нет нигде: тогда места она может занять вдвое больше:
    /// полный экран готовых точек — это 1,8 МБ, а поверх него рисуют ещё. `place` — место, которое он занял в окне, `whole` — всё окно, `bytes` — шаг, как его прислала программа. `tight` —
    /// шаг больше этого места, и лишнее обрезано.
    pub fn add(&mut self, step: &Step, place: Rect, whole: &Rect, bytes: &[u8], tight: bool, only: bool) {
        if place.empty() || (self.lost && place != *whole) {
            return;
        }
        if place != *whole && self.patch_pixels(step, place) {
            return;
        }
        let body = match *step {
            Step::Fill { color, .. } => Ok(Body::Color(color)),
            // Готовые точки за край окна не выходят: это проверено, когда шаг разбирали.
            Step::Pixels { points, .. } => copy(points.len() / 4, |words: &mut [u32]| os::bytes_of_mut(words).copy_from_slice(points)).map(Body::Points),
            _ => copy(bytes.len(), |copy: &mut [u8]| copy.copy_from_slice(bytes)).map(|bytes| Body::Other { bytes, ready: RefCell::default() }),
        };
        let Ok(body) = body else { return self.give_up() };
        let mut fresh = Part { place, body, tight };
        if fresh.solid() {
            self.cover(&place);
            self.lost &= place != *whole; // закрашено всё окно: запись начинается с чистого листа
        }
        if self.lost {
            return;
        }
        if fresh.solid() {
            self.gather(&mut fresh);
        }
        if self.size + fresh.size() > if only { 2 * MOST } else { MOST } || self.parts.try_reserve(1).is_err() {
            return self.give_up();
        }
        self.size += fresh.size();
        self.parts.push(fresh);
    }
    pub(super) fn give_up(&mut self) {
        *self = Record { lost: true, ..Record::default() };
    }
    /// Это место закрывают целиком: прежнее под ним больше не нужно.
    fn cover(&mut self, place: &Rect) {
        // Столбики спектра — это тысяча полосок в секунду, и почти все части от каждой из них в стороне: их и не считаем заново.
        let (mut kept, mut size, mut halves) = (0, self.size, Vec::new());
        self.parts.retain_mut(|part| {
            if part.place.cut(place).empty() {
                kept += 1;
                return true;
            }
            size -= part.size();
            let mut second = None;
            let stays = part.yields(place, &mut second);
            if stays {
                kept += 1;
                size += part.size();
            }
            halves.extend(second.map(|second| (kept, second)));
            stays
        });
        // С конца: вставка сдвигает всё, что после неё.
        for (at, half) in halves.into_iter().rev() {
            size += half.size();
            self.parts.insert(at, half);
        }
        self.size = size;
    }
    /// Срастить новую часть с соседними. Она ложится сверху, и прежняя поднимется вместе с ней. Так можно, только если поверх прежней
    /// ничего не лежит.
    fn gather(&mut self, fresh: &mut Part) {
        while let Some(at) = self.parts.iter().rposition(|old| old.fits(fresh)) {
            let place = self.parts[at].place;
            if self.parts[at + 1..].iter().any(|over| !over.place.cut(&place).empty()) {
                return;
            }
            let old = self.parts.remove(at);
            self.size -= old.size();
            fresh.join(old);
        }
    }
    /// Нарисовать место `seen` окна, которое стоит в `at`, прямо в кадр. Отсечение уже задано. `body` — цвет окна там, где программа ещё
    /// ничего не нарисовала.
    pub fn draw(&self, to: &mut Commands, at: &Rect, seen: &Rect, body: u32) {
        to.fill(seen, body);
        self.parts.iter().for_each(|part| part.draw(to, (at.x0, at.y0), seen));
    }
    /// Нарисовать всё окно в его картинку. Готовые команды больше не нужны: картинку только копируют.
    pub fn replay(&mut self, to: &mut Commands, whole: &Rect) {
        for part in &mut self.parts {
            part.draw(to, (0, 0), whole);
            if let Body::Other { ready, .. } = &mut part.body {
                *ready.get_mut() = Ready::default();
            }
        }
    }
}
/// Свой кусок памяти. Кончилась — это не повод остановить службу: ошибка.
fn copy<T: Default + Copy>(count: usize, fill: impl FnOnce(&mut [T])) -> Result<Vec<T>, ()> {
    let mut place = Vec::new();
    place.try_reserve_exact(count).map_err(drop)?;
    place.resize(count, T::default());
    fill(&mut place);
    Ok(place)
}
