//! Окно: последние распакованные байты, на которые ссылаются следующие, и выход из него — фильтры, а за ними читатель.
//!
//! Архиватор обещает, что дальше словаря ссылок не будет, а словарь бывает и в тридцать два мегабайта, и в гигабайт. Окно берём не больше
//! самих данных, а не поместилось и оно — такое, какое есть. Тогда о каждом байте, который понадобится из-за окна, узнаём заранее: сначала
//! проходим архив вхолостую и записываем, что откуда берут, а потом распаковываем, откладывая эти байты в сторону. Обычно их немного.
use crate::filters::{Filter, Kind};
use os::{
    Error, Result,
    alloc::{collections::VecDeque, vec::Vec},
    codec::{add, room},
};

/// Куда идут распакованные байты. `false` — больше не нужно.
pub type Out<'o> = &'o mut dyn FnMut(&[u8]) -> Result<bool>;

/// Отдаём такими кусками. Одна ссылка бывает на 4100 байтов, больше между двумя проверками `full` не прибавится.
const PORTION: usize = 32768;
/// Меньше такого окна не берём, если данных больше.
pub const LEAST: usize = 256 << 10;
/// Столько фильтров ждут своих данных самое большее.
const FILTERS: usize = 8192;
/// Столько байтов из-за окна откладываем самое большее, и столько кусков.
const ASIDE: usize = 6 << 20;
const PIECES: usize = 65536;

/// Кусок, который возьмут, когда он уже выйдет из окна.
#[derive(Clone, Copy, Default)]
struct Piece {
    from: u64,
    count: u32,
    /// Где он в `Aside::bytes`.
    at: u32,
}
/// Что понадобится из-за окна.
#[derive(Default)]
struct Aside {
    pieces: Vec<Piece>,
    bytes: Vec<u8>,
    /// Какой кусок наполняется сейчас.
    next: usize,
}
impl Aside {
    /// Сложить куски по порядку и слить те, что касаются друг друга.
    fn tidy(&mut self) {
        self.pieces.sort_unstable_by_key(|piece| piece.from);
        let mut kept = 0;
        for at in 1..self.pieces.len() {
            let (last, piece) = (self.pieces[kept], self.pieces[at]);
            let end = last.from + u64::from(last.count);
            if piece.from <= end {
                self.pieces[kept].count = (end.max(piece.from + u64::from(piece.count)) - last.from) as u32;
            } else {
                kept += 1;
                self.pieces[kept] = piece;
            }
        }
        self.pieces.truncate(kept + 1);
    }
    fn note(&mut self, from: u64, count: u32) -> Result {
        // Частый случай: берут подряд то, что лежало подряд.
        if let Some(last) = self.pieces.last_mut()
            && last.from + u64::from(last.count) == from
        {
            last.count += count;
            return Ok(());
        }
        if self.pieces.len() == PIECES {
            self.tidy();
            if self.pieces.len() > PIECES / 2 {
                return Err(Error::NO_MEMORY);
            }
        }
        add(&mut self.pieces, Piece { from, count, at: 0 })
    }
    fn get(&self, at: u64) -> Option<u8> {
        let piece = self.pieces[..self.pieces.partition_point(|piece| piece.from <= at)].last()?;
        let shift = at - piece.from;
        if shift < u64::from(piece.count) { self.bytes.get(piece.at as usize + shift as usize).copied() } else { None }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Pass {
    /// Обычная распаковка: ссылка за окно — `Lack`.
    Plain,
    /// Вхолостую: записываем, что понадобится.
    Survey,
    /// Всё нужное записано, откладываем его по дороге.
    Serve,
}

pub struct Window {
    data: Vec<u8>,
    at: usize,
    /// Пора отдавать, когда `at` дойдёт сюда.
    mark: usize,
    /// Сколько байтов потока было до начала окна.
    base: u64,
    /// Сколько байтов потока уже отдано.
    gone: u64,
    /// Где в потоке начался и где должен кончиться нынешний файл.
    begin: u64,
    end: u64,
    filters: VecDeque<Filter>,
    /// Данные для первого из фильтров.
    held: Vec<u8>,
    /// Испорченная ссылка или не хватило окна: сказать об этом сразу нельзя, скажем в `flush`.
    wrong: Option<Error>,
    /// Распаковке не хватило окна: нужен проход вхолостую.
    pub lack: bool,
    pass: Pass,
    aside: Aside,
}
impl Window {
    /// Окно на `size` байтов.
    pub fn new(size: usize) -> Result<Window> {
        Ok(Window {
            data: room(size.max(1))?,
            at: 0,
            mark: 0,
            base: 0,
            gone: 0,
            begin: 0,
            end: 0,
            filters: VecDeque::new(),
            held: Vec::new(),
            wrong: None,
            lack: false,
            pass: Pass::Plain,
            aside: Aside::default(),
        })
    }
    /// Начать поток сначала.
    pub fn again(&mut self) {
        self.restart(Pass::Plain);
    }
    /// Начать поток сначала: вхолостую, чтобы узнать, что понадобится из-за окна.
    pub fn survey(&mut self) {
        self.restart(Pass::Survey);
        self.aside = Aside::default();
    }
    /// Начать поток сначала: всё, что понадобится, уже известно.
    pub fn serve(&mut self) -> Result {
        self.restart(Pass::Serve);
        self.aside.tidy();
        let mut size = 0usize;
        for piece in &mut self.aside.pieces {
            piece.at = size as u32;
            size = size.saturating_add(piece.count as usize);
        }
        if size > ASIDE {
            return Err(Error::NO_MEMORY);
        }
        self.aside.bytes = room(size)?;
        self.aside.next = 0;
        Ok(())
    }
    fn restart(&mut self, pass: Pass) {
        (self.at, self.mark, self.base, self.gone, self.begin, self.end) = (0, 0, 0, 0, 0, 0);
        (self.wrong, self.lack, self.pass) = (None, false, pass);
        self.filters.clear();
        self.held.clear();
    }
    /// Дальше пойдёт файл в `size` байтов.
    pub fn open(&mut self, size: u64) {
        self.begin = self.total();
        self.gone = self.begin;
        self.end = self.begin.saturating_add(size);
        self.filters.clear();
        self.held.clear();
        self.set_mark();
    }
    /// Сколько байтов в потоке с самого начала.
    pub fn total(&self) -> u64 {
        self.base + self.at as u64
    }
    /// Сколько байтов файла ещё не распаковано. Меньше нуля — распаковано лишнее.
    pub fn left(&self) -> i64 {
        self.end.wrapping_sub(self.total()) as i64
    }
    fn set_mark(&mut self) {
        // Окно меньше порции бывает, только когда в него помещаются все данные.
        self.mark = self.at + PORTION;
    }
    fn wrap(&mut self) {
        while self.at >= self.data.len() {
            self.at -= self.data.len();
            self.base += self.data.len() as u64;
            self.mark = self.mark.saturating_sub(self.data.len());
        }
    }
    /// Накопилось на порцию: пора звать `flush`.
    #[inline]
    pub fn full(&self) -> bool {
        self.at >= self.mark
    }
    #[inline]
    pub fn put(&mut self, byte: u8) {
        self.data[self.at] = byte;
        self.at += 1;
        if self.at == self.data.len() {
            self.wrap();
        }
    }
    /// Повторить `count` байтов, которые были `back` байтов назад.
    #[inline]
    pub fn copy(&mut self, count: usize, back: usize) {
        let at = self.at;
        if back <= at && back != 0 && at + count < self.data.len() {
            let from = at - back;
            if back >= count {
                self.data.copy_within(from..from + count, at);
            } else {
                // Куски перекрываются: байт повторяют тот, который только что записали.
                for place in at..at + count {
                    self.data[place] = self.data[place - back];
                }
            }
            self.at = at + count;
        } else {
            self.copy_far(count, back);
        }
    }
    #[inline(never)]
    fn copy_far(&mut self, count: usize, back: usize) {
        let (size, total) = (self.data.len(), self.total());
        if back == 0 || back as u64 > total {
            // До начала данных ничего нет. UnRAR пишет нули, и мы так же.
            (0..count).for_each(|_| self.put(0));
        } else if back <= size {
            let mut from = if back <= self.at { self.at - back } else { self.at + size - back };
            if from > self.at && from + count <= size && self.at + count < size {
                self.data.copy_within(from..from + count, self.at);
                self.at += count;
                return;
            }
            for _ in 0..count {
                self.put(self.data[from]);
                from = if from + 1 == size { 0 } else { from + 1 };
            }
        } else {
            let from = total - back as u64;
            match self.pass {
                Pass::Plain => (self.lack, self.wrong) = (true, Some(Error::NO_MEMORY)),
                Pass::Survey => self.wrong = self.wrong.or(self.aside.note(from, count as u32).err()),
                Pass::Serve => {}
            }
            for shift in 0..count as u64 {
                self.put(self.aside.get(from + shift).unwrap_or(0));
            }
        }
    }
    /// Когда распакуются байты с `start` (считая отсюда), пропустить `count` из них через фильтр.
    pub fn filter(&mut self, kind: Kind, start: u32, count: u32) -> Result {
        if self.filters.len() == FILTERS {
            return Err(Error::BAD_VALUE);
        }
        self.filters.push_back(Filter { kind, start: self.total() + u64::from(start), count });
        Ok(())
    }
    pub fn forget_filters(&mut self) {
        let (start, count) = (self.gone - self.held.len() as u64, self.held.len() as u32);
        self.filters.clear();
        if count != 0 {
            self.filters.push_back(Filter { kind: Kind::Nothing, start, count });
        }
    }
    /// Данные для первого фильтра уже все собрались, а его ещё не звали.
    fn ready(&self) -> bool {
        self.filters.front().is_some_and(|filter| filter.start <= self.gone && self.held.len() >= filter.count as usize)
    }
    /// Отдать всё, что распаковано. `false` — читателю хватит; окно при этом в порядке, и распаковку можно продолжить.
    pub fn flush(&mut self, out: Out) -> Result<bool> {
        let total = self.total();
        // Байтов больше, чем обещано: испорченный архив мог бы разворачиваться без конца.
        if let Some(why) = self.wrong.take() {
            return Err(why);
        }
        if total > self.end || total - self.gone > self.data.len() as u64 {
            return Err(Error::BAD_VALUE);
        }
        self.set_mark();
        self.keep_aside(total);
        if self.pass == Pass::Survey {
            self.gone = total;
            self.filters.clear();
            return Ok(true);
        }
        let mut more = true;
        while self.gone < total || self.ready() {
            // Начало этого фильтра уже отдано: такого в целом архиве не бывает.
            while self.held.is_empty() && self.filters.front().is_some_and(|filter| filter.start < self.gone) {
                self.filters.pop_front();
            }
            let to = match self.filters.front() {
                Some(filter) if filter.start <= self.gone => total.min(filter.start + u64::from(filter.count)),
                Some(filter) => total.min(filter.start),
                None => total,
            };
            let filtered = self.filters.front().is_some_and(|filter| filter.start <= self.gone);
            // Через край окна данные идут двумя кусками.
            let from = (self.gone + self.data.len() as u64 - self.base) as usize % self.data.len();
            let part = ((to - self.gone) as usize).min(self.data.len() - from);
            self.gone += part as u64;
            if !filtered {
                more &= out(&self.data[from..from + part])?;
                continue;
            }
            self.held.try_reserve(part).map_err(|_| Error::NO_MEMORY)?;
            self.held.extend_from_slice(&self.data[from..from + part]);
            more &= self.filtered(out)?;
        }
        Ok(more)
    }
    /// Данные первого фильтра собрались — пропустить через него и через те, что стоят на том же месте за ним.
    fn filtered(&mut self, out: Out) -> Result<bool> {
        let Some(first) = self.filters.front().copied().filter(|first| self.held.len() >= first.count as usize) else { return Ok(true) };
        let mut held = core::mem::take(&mut self.held);
        while let Some(filter) = self.filters.front().copied().filter(|filter| (filter.start, filter.count) == (first.start, first.count)) {
            filter.kind.run(&mut held, (first.start - self.begin) as u32)?;
            self.filters.pop_front();
        }
        let more = out(&held)?;
        held.clear();
        self.held = held;
        Ok(more)
    }
    /// Отложить то из новых байтов, что понадобится, когда они уйдут из окна.
    fn keep_aside(&mut self, total: u64) {
        if self.pass != Pass::Serve {
            return;
        }
        while let Some(piece) = self.aside.pieces.get(self.aside.next) {
            let end = piece.from + u64::from(piece.count);
            for at in piece.from.max(self.gone)..end.min(total) {
                let from = (at + self.data.len() as u64 - self.base) as usize % self.data.len();
                self.aside.bytes[piece.at as usize + (at - piece.from) as usize] = self.data[from];
            }
            if end > total {
                break;
            }
            self.aside.next += 1;
        }
    }
    /// Файл кончился: всё ли отдано.
    pub fn close(&self) -> Result {
        if self.pass == Pass::Survey || self.gone == self.end && self.held.is_empty() { Ok(()) } else { Err(Error::BAD_VALUE) }
    }
}
