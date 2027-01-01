//! Прямой эфир (`MUSIC_LIVE`): файл, которого нет. Байты приносит программа, забирает модуль формата, а здесь — труба между ними.
//!
//! ```text
//!   программа ──MUSIC_FEED──▶ [ старые | принесённые наперёд ] ──CODEC_READ──▶ модуль
//! ```
//! Модуль читает по смещению, как обычный файл, и думает, что файл очень длинный. Прочитанное держим ещё немного: разборщик, который ищет
//! начало кадра, возвращается назад. Модулю нечего дать — его вызов остаётся без ответа, пока не придут байты. Программе некуда нести —
//! без ответа остаётся её вызов: так сеть узнаёт, что спешить незачем.
use os::{Error, Request, abi::*, alloc::collections::VecDeque};

/// Столько байтов держим наперёд: при самой высокой скорости эфира, 320 килобитов в секунду, это шесть секунд.
const AHEAD: usize = 256 * 1024;

#[derive(Default)]
pub struct Live {
    bytes: VecDeque<u8>,
    /// Какой это по счёту байт потока — первый в `bytes`.
    start: u64,
    /// Докуда модуль уже прочитал.
    place: u64,
    /// Программа принесла байты, а места нет.
    feed: Option<Request>,
    /// Модуль ждёт байтов с этого места.
    wants: Option<(Request, u64)>,
    over: bool,
}
impl Live {
    pub fn with_header(header: &[u8]) -> Self {
        Self { bytes: header.iter().copied().collect(), ..Self::default() }
    }
    /// Модуль стоит не потому, что задумался: ему нечего читать.
    pub fn waits(&self) -> bool {
        self.wants.is_some()
    }
    pub fn feed(&mut self, request: Request) {
        if request.in_size() > MUSIC_FEED_LIMIT as usize || self.feed.as_ref().is_some_and(|old| !old.given_up()) {
            let _ = request.refuse(Error::BAD_VALUE);
            return;
        }
        self.feed = Some(request);
        self.pump();
    }
    pub fn read(&mut self, request: Request, offset: u64) {
        self.wants = Some((request, offset));
        self.pump();
    }
    pub fn close(&mut self) {
        for one in [self.feed.take(), self.wants.take().map(|(request, _)| request)].into_iter().flatten() {
            let _ = one.refuse(Error::STOPPED);
        }
    }
    pub fn tick(&mut self) {
        self.feed.take_if(|feed| feed.given_up());
        self.wants.take_if(|(wants, _)| wants.given_up());
    }
    fn pump(&mut self) {
        loop {
            let ahead = (self.start + self.bytes.len() as u64).saturating_sub(self.place) as usize;
            if let Some(feed) = self.feed.take_if(|feed| ahead + feed.in_size() <= AHEAD) {
                self.over |= feed.in_size() == 0;
                let _ = if self.add(&feed) { feed.reply(0, [0; 4], &[]) } else { feed.refuse(Error::BAD_VALUE) };
            }
            let Some((request, offset)) = self.wants.take() else { return };
            let end = self.start + self.bytes.len() as u64;
            if offset < self.start || offset > end + u64::from(CODEC_BACK) {
                // Так далеко ни назад, ни вперёд не ходят: модуль перепутал эфир с файлом.
                let _ = request.refuse(Error::BAD_VALUE);
                return;
            }
            if offset >= end {
                if self.over {
                    let _ = request.reply(0, [0; 4], &[]);
                } else {
                    self.wants = Some((request, offset));
                }
                return;
            }
            let from = (offset - self.start) as usize;
            let size = request.out_size().min(self.bytes.len() - from);
            let (first, second) = self.bytes.as_slices();
            let one = &first[from.min(first.len())..(from + size).min(first.len())];
            let two = &second[from.saturating_sub(first.len())..(from + size).saturating_sub(first.len())];
            if request.store(0, one).is_ok() && (two.is_empty() || request.store(one.len(), two).is_ok()) {
                let _ = request.reply(0, [size as u32, 0, 0, 0], &[]);
            }
            self.place = self.place.max(offset + size as u64);
            // Старое — то, что дальше CODEC_BACK от прочитанного.
            let old = self.place.saturating_sub(u64::from(CODEC_BACK)).saturating_sub(self.start) as usize;
            self.bytes.drain(..old);
            self.start += old as u64;
        }
    }
    /// Байты программы — в конец.
    fn add(&mut self, feed: &Request) -> bool {
        let (from, size) = (self.bytes.len(), feed.in_size());
        if self.bytes.try_reserve(size).is_err() {
            return false;
        }
        self.bytes.resize(from + size, 0);
        if super::pour(feed, &mut self.bytes, from) {
            return true;
        }
        self.bytes.truncate(from);
        false
    }
}
