//! Открытая песня (`abi/music.h`): труба между модулем формата и программой, которая слушает.
//!
//! ```text
//!   модуль ──CODEC_SOUND_PUT──▶ [ запас: секунда звука ] ──MUSIC_READ──▶ программа
//!          ◀──приказ──────────────────────────────────── MUSIC_SEEK, MUSIC_SONG
//! ```
//! КАК ТРУБА РАБОТАЕТ. Модуль играет быстрее, чем слушает человек, поэтому запас почти всегда полон. Когда места нет, вызов модуля
//! остаётся без ответа: модуль стоит и ждёт, процессор свободен. Программа забрала кусок — место появилось, модулю отвечаем «дальше».
//! Если же программа пришла за звуком, а запас пуст, без ответа остаётся её вызов.
//!
//! ПЕРЕМОТКА. Старый звук в запасе больше не нужен — забываем его сразу. Модулю приказ отдаём ответом на его очередной кусок: если
//! кусок уже ждёт места — тут же. Кусок при этом выбрасываем: он ещё с прежнего места песни. Модуль переходит куда велено и говорит,
//! куда попал (`CODEC_SOUND_AT`), — с этой минуты звук снова настоящий, и программа получает свой ответ.
use os::{
    Error, Request, Result,
    abi::*,
    alloc::{collections::VecDeque, vec::Vec},
};

/// Обложка бывает большой фотографией, но не больше этого.
const PICTURE_MOST: usize = 8 << 20;
/// Столько записей о громкости голосов ждут программу; лишние — самые старые — забываем.
const LEVELS_MOST: usize = 512;
/// Записи для микросхем занимают мало, и в запас влезли бы минуты песни. Столько секунд держим: громкость голосов за это время помещается.
const CHIPS_AHEAD: u64 = 4;

#[derive(Default)]
pub struct Song {
    pub about: music_about,
    /// `MUSIC_PCM`, `MUSIC_CHIPS` или `MUSIC_ABOUT`.
    pub mode: u32,
    pub picture: Vec<u8>,
    /// О песне с этой обложкой уже рассказали: следующий кусок будет от обложки другой песни.
    fresh: bool,
    /// Готовый звук, который программа ещё не забрала.
    ready: VecDeque<u8>,
    /// Сколько байтов держать наперёд.
    most: usize,
    /// Сколько единиц времени в записях для микросхем, которые лежат в запасе, и сколько там держать.
    waits: u64,
    most_waits: u64,
    /// Программа получила записи для General Sound до первой «играть», а с ними и весь файл.
    begun: bool,
    levels: VecDeque<music_levels>,
    /// Вызов модуля, которому нет места: ответим, когда появится.
    put: Option<Request>,
    /// Модуль доиграл песню и ждёт приказа.
    end: Option<Request>,
    /// Программа ждёт звука.
    read: Option<Request>,
    /// Приказ, которого модуль ещё не слышал.
    order: Option<(u32, u32)>,
    /// Громкость не ровнять. Модулю говорим об этом с каждым приказом: так выбор не пропадёт, даже если приказ устарел и его сменил новый.
    pub plain: bool,
    /// Программа ждёт, пока приказ исполнят.
    turn: Option<Request>,
    /// Модуля больше нет: он закончился сам или сломался.
    over: Option<Error>,
    /// Модуль рассказал о песне. Об эфире программа спрашивает отдельно и может ждать этого ответа.
    known: bool,
    know: Option<Request>,
    /// Который раз модуль о ней рассказывает: в эфире песни сменяют друг друга.
    told: u32,
}

/// Сколько байтов в одном кадре или в одной записи: резать поток можно только между ними.
fn piece(sample: u16) -> usize {
    if sample == 0 {
        return size_of::<sound_item>();
    }
    let one = if u32::from(sample) & 0xFF == AUDIO_S16 { 2 } else { 4 };
    if u32::from(sample) & AUDIO_MONO != 0 { one } else { one * 2 }
}

/// Сколько времени занимают эти записи и есть ли среди них SOUND_GS_PLAY.
fn count<'a>(items: impl Iterator<Item = &'a u8>) -> (u64, bool) {
    let (mut waits, mut begun, mut item) = (0, false, [0; 4]);
    for (at, byte) in items.enumerate() {
        item[at % 4] = *byte;
        if at % 4 == 3 {
            match item[0].into() {
                SOUND_WAIT => waits += u64::from(u32::from_le_bytes([item[1], item[2], item[3], 0])),
                SOUND_GS_PLAY => begun = true,
                _ => {}
            }
        }
    }
    (waits, begun)
}

impl Song {
    pub fn new(mode: u32) -> Song {
        Song { mode, ..Song::default() }
    }
    /// Вызов модуля лежит у нас без ответа: модуль не завис, это мы заставляем его ждать.
    pub fn holds(&self) -> bool {
        self.put.is_some() || self.end.is_some()
    }

    /// Модуль рассказал о песне. Числа пришли из чужого файла: проверяем, что с ними можно работать.
    pub fn head(&mut self, mut about: music_about, live: bool) -> Result {
        let sample = u32::from(about.sample);
        let good = match self.mode {
            MUSIC_ABOUT => true,
            MUSIC_CHIPS if sample == 0 => about.rate != 0 && about.step != 0,
            _ => (4000..=192_000).contains(&about.rate) && matches!(sample & !AUDIO_MONO, AUDIO_S16 | AUDIO_S32 | AUDIO_F32),
        };
        // В эфире началась другая песня. Поток звука при этом один и тот же, и вид отсчётов посреди него не меняется.
        let next = live && self.known;
        if !good || next && (about.rate, about.sample) != (self.about.rate, self.about.sample) {
            return Err(Error::BAD_VALUE);
        }
        if next && self.fresh {
            self.picture = Vec::new(); // у этой песни обложки нет, а прежняя — не её
        }
        self.told += 1;
        self.fresh = true;
        if self.mode != MUSIC_ABOUT {
            about.picture = self.picture.len() as u32;
        }
        about.songs = about.songs.max(1);
        about.voices = about.voices.min(MUSIC_VOICES as u8);
        self.about = about;
        self.known = true;
        if let Some(know) = self.know.take() {
            let _ = know.reply(0, [self.told, 0, 0, 0], os::bytes_of(&[self.about]));
        }
        // Секунда звука: столько же, сколько длится самая долгая заминка диска. Записи для микросхем — мелочь, их держим по числу.
        let second = about.rate as usize * piece(about.sample);
        self.most = if sample == 0 { 65536 } else { second.clamp(65536, 1 << 20) };
        self.most_waits = u64::from(about.rate) * CHIPS_AHEAD;
        Ok(())
    }
    /// Кусок обложки.
    pub fn add_picture(&mut self, request: &Request, data: &[u8]) -> Result {
        if core::mem::replace(&mut self.fresh, false) {
            self.picture = Vec::new(); // первый кусок обложки следующей песни
        }
        let (from, size) = (self.picture.len(), request.in_size());
        if from + size > PICTURE_MOST || self.picture.try_reserve(size).is_err() {
            return Err(Error::TOO_BIG);
        }
        self.picture.resize(from + size, 0);
        if super::take(request, data, &mut self.picture[from..]) { Ok(()) } else { Err(Error::BAD_VALUE) }
    }
    pub fn add_levels(&mut self, request: &Request, data: &[u8]) -> Result {
        const ONE: usize = size_of::<music_levels>();
        let mut bytes = os::alloc::vec![0; request.in_size().min(LEVELS_MOST * ONE)];
        if !super::take(request, data, &mut bytes) {
            return Err(Error::BAD_VALUE);
        }
        if self.turn.is_some() {
            return Ok(()); // модуль ещё не знает о перемотке: это громкость прежнего места
        }
        for one in bytes.chunks_exact(ONE) {
            let mut level = music_levels::default();
            os::bytes_of_mut(core::slice::from_mut(&mut level)).copy_from_slice(one);
            if self.levels.len() == LEVELS_MOST {
                self.levels.pop_front();
            }
            self.levels.push_back(level);
        }
        Ok(())
    }

    // ---- Модуль ----

    /// Модуль принёс кусок звука (`end` — сказал, что песня кончилась). Ответим сразу или когда появится место.
    pub fn put(&mut self, request: Request, end: bool) {
        if !end {
            let size = request.in_size();
            if size == 0 || size > CODEC_SOUND_LIMIT as usize || size % piece(self.about.sample) != 0 {
                let _ = request.refuse(Error::BAD_VALUE);
                return;
            }
        }
        *(if end { &mut self.end } else { &mut self.put }) = Some(request);
        self.pump();
    }
    /// Модуль исполнил приказ, звук пойдёт с этой миллисекунды.
    pub fn at(&mut self, ms: u32) {
        // Приказ мог устареть, пока его исполняли: человек тянет полосу времени дальше. Тогда ответ — за следующим.
        if self.order.is_none() {
            if let Some(turn) = self.turn.take() {
                let _ = turn.reply(0, [ms, 0, 0, 0], os::bytes_of(&[self.about]));
            }
        }
    }
    /// Модуля больше нет.
    pub fn over(&mut self, why: Error) {
        self.over = Some(why);
        (self.put, self.end) = (None, None);
        if let Some(know) = self.know.take() {
            let _ = know.refuse(why);
        }
        if let Some(turn) = self.turn.take() {
            let _ = turn.refuse(why);
        }
        self.pump();
    }

    // ---- Программа ----

    /// Программа ждёт, пока модуль поймёт, что за звук идёт в эфире.
    pub fn know(&mut self, request: Request) {
        let _ = match self.over {
            _ if self.known => request.reply(0, [self.told, 0, 0, 0], os::bytes_of(&[self.about])),
            Some(why) => request.refuse(why),
            None => {
                self.know = Some(request);
                return;
            }
        };
    }
    /// Программа просит звук.
    pub fn read(&mut self, request: Request) {
        if !self.known || request.out_size() < piece(self.about.sample) || self.read.as_ref().is_some_and(|old| !old.given_up()) {
            let _ = request.refuse(Error::BAD_VALUE);
            return;
        }
        self.read = Some(request);
        self.pump();
    }
    /// Приказ модулю: перемотать или начать другую песню файла.
    pub fn order(&mut self, request: Request, what: u32, number: u32) {
        if let Some(why) = self.over {
            let _ = request.refuse(why);
            return;
        }
        if let Some(old) = self.turn.replace(request) {
            let _ = old.refuse(Error::STOPPED);
        }
        self.order = Some((what, number));
        self.ready.clear();
        self.waits = 0;
        self.levels.clear();
        self.pump();
    }
    pub fn levels(&mut self, request: Request) {
        const ONE: usize = size_of::<music_levels>();
        let count = self.levels.len().min(request.out_size() / ONE);
        let told: Vec<music_levels> = self.levels.drain(..count).collect();
        let _ = request.reply(0, [count as u32, 0, 0, 0], os::bytes_of(&told));
    }
    /// Программа ушла или закрыла песню: все, кто ждёт, больше не ждут. Модуль по отказу поймёт, что работа не нужна.
    pub fn close(&mut self) {
        for one in [self.put.take(), self.end.take(), self.read.take(), self.turn.take(), self.know.take()].into_iter().flatten() {
            let _ = one.refuse(Error::STOPPED);
        }
    }

    /// Протолкнуть всё, что можно: приказ — модулю, его кусок — в запас, запас — программе.
    fn pump(&mut self) {
        if self.order.is_some() {
            if let Some(call) = self.put.take().or_else(|| self.end.take()) {
                let (what, number) = self.order.take().unwrap_or_default();
                let again = self.about.sample == 0 && self.about.cards == EVO_CARD_GS && !self.begun;
                let _ = call.reply(0, [what, number, again.into(), self.plain.into()], &[]);
            }
        }
        loop {
            // Место есть, если кусок помещается целиком. В пустой запас берём любой: иначе большой кусок ждал бы вечно.
            let early = self.waits < self.most_waits || self.about.sample != 0;
            if let Some(put) = self.put.take_if(|put| self.ready.is_empty() || early && self.ready.len() + put.in_size() <= self.most) {
                let taken = self.swallow(&put);
                let _ = if taken { put.reply(0, [CODEC_GO, 0, 0, 0], &[]) } else { put.refuse(Error::BAD_VALUE) };
            }
            let Some(read) = self.read.take() else { return };
            if self.ready.is_empty() {
                // Отдавать нечего. Песня кончилась — так и скажем; нет — пусть программа ждёт.
                let _ = match self.over {
                    Some(why) => read.refuse(why),
                    None if self.end.is_some() && self.turn.is_none() => read.reply(0, [0; 4], &[]),
                    None => {
                        self.read = Some(read);
                        return;
                    }
                };
                return;
            }
            let one = piece(self.about.sample);
            let size = read.out_size().min(self.ready.len()) / one * one;
            let (first, second) = self.ready.as_slices();
            let here = size.min(first.len());
            // Программа могла уйти, не дождавшись: тогда звук остаётся для её следующего вызова.
            let sent = read.store(0, &first[..here]).and_then(|_| if size > here { read.store(here, &second[..size - here]) } else { Ok(0) });
            if sent.is_ok() && read.reply(0, [size as u32, 0, 0, 0], &[]).is_ok() {
                if self.about.sample == 0 {
                    let (waits, begun) = count(self.ready.range(..size));
                    self.waits -= waits;
                    self.begun |= begun;
                }
                self.ready.drain(..size);
            }
        }
    }
    /// Забрать кусок у модуля в запас.
    fn swallow(&mut self, put: &Request) -> bool {
        let (from, size) = (self.ready.len(), put.in_size());
        if self.ready.try_reserve(size).is_err() {
            return false;
        }
        self.ready.resize(from + size, 0);
        if !super::pour(put, &mut self.ready, from) {
            self.ready.truncate(from);
            return false;
        }
        if self.about.sample == 0 {
            self.waits += count(self.ready.range(from..)).0;
        }
        true
    }
    /// Раз в секунду: программа могла не дождаться звука и уйти.
    pub fn tick(&mut self) {
        self.read.take_if(|read| read.given_up());
        self.turn.take_if(|turn| turn.given_up());
        self.know.take_if(|know| know.given_up());
    }
}
