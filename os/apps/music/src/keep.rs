//! Что «Музыка» помнит, пока она закрыта: настройки, очередь, песню и место в ней.
//!
//! НАСТРОЙКИ — громкость, повтор, выход и прочее — хранит служба `settings`, ключи `music.…`.
//!
//! ОЧЕРЕДЬ И МЕСТО лежат в своей папке программы: `/data/queue.txt` и `/data/place.txt`. Файлов два, потому что очередь бывает длинной, но меняется
//! редко, а место — одна строка, и новая она с каждой песней.
//!
//! КОГДА ПИШЕМ. Через полторы секунды после последней перемены и когда программу закрывают. Пока песня просто идёт — не пишем: у памяти, где всё
//! это лежит, число записей не бесконечно. Поэтому после выключения питания песня начнётся сначала, а после закрытия — с того же места. Пишет
//! отдельный поток: запись длится десятки миллисекунд, и на это время окно замирало бы.
//!
//! КОГДА ЧИТАЕМ. При запуске без файла. Песня встаёт на паузу на своём месте: сама музыка не заиграет, пока о ней не попросят.
use crate::{
    BLIND, Cards, Music, Phase, SECTIONS,
    queue::{Fresh, Item, Repeat, Tags},
};
use os::{
    Error, Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    files::Files,
    settings::Settings,
    worker::Worker,
};

const QUEUE: &str = "/data/queue.txt";
const PLACE: &str = "/data/place.txt";
/// Первая строка файла очереди: вид записи может когда-нибудь смениться.
const HEAD: &str = "OS31 queue 1";
/// Сколько после последней перемены ждать, прежде чем писать, и сколько при запуске ждать, пока найдутся карты Evo. Микросекунды.
const SAVE: u64 = 1_500_000;
const PATIENCE: u64 = 10_000_000;

/// Что записать.
pub enum Note {
    Setting(&'static str, String),
    File(&'static str, String),
}
/// Записать не вышло: который файл.
pub struct Lost(&'static str);
pub static KEEP: Worker<Vec<Note>, Lost> = Worker::new();

pub fn write(notes: Vec<Note>, tell: &dyn Fn(Lost)) {
    for note in notes {
        let (what, done) = match &note {
            Note::Setting(key, value) => (key, set(key, value)),
            Note::File(path, text) => (path, put(path, text)),
        };
        // Своей папки нет у программы, запущенной не с диска: помнить ей негде, и это не беда.
        if let Err(why) = done
            && why != Error::NOT_FOUND
        {
            os::warn!("{what} was not saved: {why}");
            if let Note::File(path, _) = note {
                tell(Lost(path));
            }
        }
    }
}
/// Одинаковое не пишем.
fn set(key: &str, value: &str) -> Result {
    let settings = Settings::open()?;
    if settings.get(key).unwrap_or_default() == value { Ok(()) } else { settings.set(key, value) }
}
/// Новый файл встаёт на место прежнего, только когда записан весь: выключат питание посреди записи — останется прежний.
fn put(path: &str, text: &str) -> Result {
    let (files, fresh) = (Files::open()?, format!("{path}.new"));
    let file = files.file(&fresh, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?;
    file.write_at(0, text.as_bytes())?;
    file.close()?;
    files.replace(&fresh, path)
}
/// Файла ещё нет — пусто. А не прочитался он — это не то же самое: `None`, и записывать поверх него пустое нельзя.
fn read(path: &str) -> Option<String> {
    let read = || match Files::open().and_then(|files| files.read(path)) {
        Err(Error::NOT_FOUND) => Ok(Vec::new()),
        read => read,
    };
    for _ in 0..3 {
        match read() {
            Ok(read) => return Some(String::from_utf8(read).unwrap_or_default()),
            Err(why) => os::warn!("{path} was not read: {why}"),
        }
        os::sleep(core::time::Duration::from_millis(100));
    }
    None
}

/// Очередь текстом: песня — строка, в ней через табуляцию длина в секундах, карты Evo («-» — неизвестно), название, исполнитель и путь.
fn text_of(items: &[Item]) -> String {
    let mut text = format!("{HEAD}\n");
    for item in items {
        let tags = item.tags.clone().unwrap_or_default();
        let plain = |text: &str| -> String { text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect() };
        let cards = tags.cards.map_or("-".into(), |cards| format!("{cards}"));
        text += &format!("{}\t{cards}\t{}\t{}\t{}\n", tags.length, plain(&tags.title), plain(&tags.artist), item.path);
    }
    text
}
fn songs_of(text: &str) -> Vec<Fresh> {
    let mut lines = text.lines();
    if lines.next() != Some(HEAD) {
        return Vec::new();
    }
    let song = |line: &str| {
        let mut parts = line.splitn(5, '\t');
        let (length, cards) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok());
        let (title, artist, path) = (parts.next()?.into(), parts.next()?.into(), parts.next()?.into());
        let tags = Tags { title, artist, length, cards };
        // Подписи прочитать не успели — прочитаем, когда строка будет видна.
        Some(Fresh { path, tags: Some(tags).filter(|tags| *tags != Tags::default()) })
    };
    lines.filter_map(song).collect()
}
/// Примета текста: чтобы не писать то, что уже записано.
fn mark(text: &str) -> u64 {
    text.bytes().fold(0xCBF2_9CE4_8422_2325, |mark, byte| (mark ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3))
}

/// Что уже записано.
#[derive(Default)]
pub struct Kept {
    edits: u32,
    queue: u64,
    place: u64,
    /// От чего зависит место: какая запись играет, какая песня файла, стоит ли на паузе.
    seen: (Option<u32>, u32, bool),
    /// Где мы сейчас.
    pub here: Option<Back>,
}
/// Место в очереди и в песне.
#[derive(Clone, Copy)]
pub struct Back {
    pub item: u32,
    /// Которая песня файла; `None` — в нём одна.
    pub song: Option<u32>,
    pub at: u32,
}

impl Music {
    /// Настройка сменилась: записать, когда человек перестанет её крутить.
    pub fn later(&mut self) {
        self.save_at = Some(os::clock_us() + SAVE);
    }
    /// Зовётся на каждом круге окна: не сменилась ли очередь или песня.
    pub fn remember(&mut self) {
        self.unkept();
        // Песня открывается или не открылась — место прежнее. Кончилась — в другой раз она с начала. У эфира места нет.
        if let (Some(item), Some(about), Phase::Playing | Phase::Paused | Phase::Ended) = (self.queue.now, &self.sound.about, self.sound.phase) {
            let at = if self.sound.phase == Phase::Ended || about.live { 0 } else { self.sound.at };
            self.kept.here = Some(Back { item, song: Some(about.song).filter(|_| about.songs > 1), at });
        }
        let seen = (self.queue.now, self.sound.about.as_ref().map_or(0, |about| about.song), self.sound.phase == Phase::Paused);
        if seen != self.kept.seen || self.queue.edits != self.kept.edits && self.save_at.is_none() {
            self.kept.seen = seen;
            self.later();
        }
    }
    /// Записать не вышло — забываем, что записали: со следующей переменой или при закрытии запишем снова. Ответ — было ли такое.
    fn unkept(&mut self) -> bool {
        let lost = KEEP.take();
        for Lost(path) in &lost {
            if *path == QUEUE {
                (self.kept.queue, self.kept.edits) = (0, self.queue.edits.wrapping_sub(1));
            } else {
                self.kept.place = 0;
            }
        }
        !lost.is_empty()
    }
    /// Записать всё, что изменилось. `closing` — программу закрывают.
    pub fn save(&mut self, closing: bool) {
        if self.save_at.take().is_none() && !closing {
            return;
        }
        let repeat = match self.queue.repeat {
            Repeat::No => "no",
            Repeat::All => "all",
            Repeat::One => "one",
        };
        let yes = |on: bool| if on { "yes" } else { "no" };
        let blind = BLIND.iter().filter(|card| self.trusted & card.1 != 0).map(|card| card.0);
        let settings = [
            ("music.volume", format!("{}", self.volume)),
            ("music.mute", yes(self.muted).into()),
            ("music.repeat", repeat.into()),
            ("music.shuffle", yes(self.queue.shuffle).into()),
            ("music.even", yes(self.even).into()),
            ("music.list", yes(self.list).into()),
            ("music.tab", if self.browse { "library" } else { "queue" }.into()),
            ("music.section", SECTIONS[self.shelf.section].word.into()),
            ("music.output", self.route.clone().unwrap_or_default()),
            ("music.cards", self.chosen.then_some("on").into_iter().chain(blind).collect::<Vec<_>>().join(" ")),
        ];
        let mut notes: Vec<Note> = settings.into_iter().map(|(key, value)| Note::Setting(key, value)).collect();
        // Подписи песен прочитались уже после записи — ради них одних файл не переписываем, пока программу не закроют.
        if closing || self.queue.edits != self.kept.edits {
            self.kept.edits = self.queue.edits;
            let text = text_of(&self.queue.items);
            if core::mem::replace(&mut self.kept.queue, mark(&text)) != self.kept.queue {
                notes.push(Note::File(QUEUE, text));
            }
        }
        let text = self.place();
        if core::mem::replace(&mut self.kept.place, mark(&text)) != self.kept.place {
            notes.push(Note::File(PLACE, text));
        }
        KEEP.give(notes);
    }
    /// Программу закрывают: дождаться, пока всё запишется. Диск отказал — пробуем ещё, пока не выйдет срок: потом помнить будет некому.
    pub fn leave(&mut self) {
        let end = os::clock_us() + 3_000_000;
        loop {
            self.save(true);
            let mut lost = false;
            while KEEP.busy() && os::clock_us() < end {
                os::sleep(core::time::Duration::from_millis(5));
                lost |= self.unkept();
            }
            lost |= self.unkept();
            if !lost || os::clock_us() >= end {
                return;
            }
            os::sleep(core::time::Duration::from_millis(200));
        }
    }
    /// Место: номер строки очереди, песня файла («-» — в нём одна), миллисекунда и путь. Очередь пуста или играть было нечего — пусто.
    fn place(&self) -> String {
        let Some(row) = self.queue.here() else { return String::new() };
        let (song, at) = self.kept.here.filter(|here| Some(here.item) == self.queue.now).map_or((None, 0), |here| (here.song, here.at));
        let song = song.map_or("-".into(), |song| format!("{song}"));
        format!("{row}\t{song}\t{at}\t{}\n", self.queue.items[row].path)
    }

    // ---- Запуск ----

    /// Вспомнить очередь и песню.
    pub fn recall(&mut self) {
        // Не прочиталась — считаем, что в файле как раз пустая очередь: тогда, пока человек не соберёт новую, прежнюю никто не тронет.
        let (queue, place) = (read(QUEUE).unwrap_or_else(|| text_of(&[])), read(PLACE).unwrap_or_default());
        self.queue.insert(0, songs_of(&queue));
        (self.kept.edits, self.kept.queue, self.kept.place) = (self.queue.edits, mark(&queue), mark(&place));
        let mut parts = place.trim_end_matches('\n').splitn(4, '\t');
        let (row, song, at, path) = (parts.next(), parts.next(), parts.next(), parts.next().unwrap_or_default());
        let row = row.and_then(|row| row.parse().ok()).unwrap_or(0);
        // Файла два, и питание могло пропасть между их записями: тогда песня стоит на другой строке.
        let known = self.queue.items.get(row).filter(|item| item.path == path).or_else(|| self.queue.items.iter().find(|item| item.path == path));
        let Some(item) = known.map(|item| item.id) else { return };
        let number = |text: Option<&str>| text.and_then(|text| text.parse().ok());
        self.back = Some(Back { item, song: number(song), at: number(at).unwrap_or(0) });
        self.kept.here = self.back;
        self.path = path.into();
        self.queue.play(item);
        self.queue.set_shuffle(self.queue.shuffle); // порядок «вперемешку» — новый, и начинается он с этой песни
        self.kept.seen = (Some(item), 0, false);
        self.since = os::clock_us();
        self.show_now();
    }
    /// Открыть вспомненную песню и поставить её на паузу. Кто её сыграет, зависит от карт Evo, поэтому сначала пусть найдутся. Станцию без просьбы не
    /// открываем: эфир на паузу не поставить.
    pub fn resume(&mut self) {
        let Some(back) = self.back.filter(|_| !self.on_air()) else { return };
        let looking = self.chosen && self.cards == Cards::Looking && os::clock_us() < self.since + PATIENCE;
        if !looking {
            self.start_at(back.item, true, true);
        }
    }
}
