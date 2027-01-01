//! Модуль формата звука: песня и круг игры (`abi/codec.h`, `abi/music.h`).
//!
//! Модулю остаётся описать песню и уметь три вещи: отдать следующий кусок звука, перейти в другое место, начать другую песню файла.
//! Когда именно всё это делать, решает круг в [`sounds`]: он сам ждёт места у службы, слушает её приказы и считает время.
//!
//! ```ignore
//! os::program!(main);
//! fn main() -> os::Result {
//!     os::codec::sounds(|job, source| MySong::open(job, source))
//! }
//! impl os::codec::Tune for MySong { … }
//! ```
//!
//! ДВА РОДА ЗВУКА. Обычно это отсчёты: [`Out::pcm16`], [`Out::pcm32`], [`Out::float`]. Музыку микросхем можно ещё отдать записями в их
//! регистры ([`Out::chip`], [`Out::wait`]): их сыграет настоящая карта Evo. На каких картах можно, сказано в [`Job::cards`]; выбрал модуль
//! записи — оставляет [`Song::sample`] нулём.
use super::{Host, Job, Source, room};
use crate::{Call, Error, Result, Service, abi::*, bytes_of};
use alloc::{boxed::Box, string::String, vec::Vec};

/// Где лежит обложка.
#[derive(Clone, Default)]
pub enum Cover {
    #[default]
    None,
    /// Куском самого файла: с какого байта и сколько.
    Place(u64, usize),
    Data(Vec<u8>),
}

/// Что модуль знает о песне. Чего не знает — оставляет нулём или пустым.
#[derive(Clone, Default)]
pub struct Song {
    /// Кадров в секунду. У записей для микросхем — единиц времени в секунде.
    pub rate: u32,
    /// Единиц времени в обычном шаге песни: только для записей микросхем.
    pub step: u32,
    /// Вид отсчётов: `AUDIO_S16` и другие, с признаком `AUDIO_MONO`; 0 — это записи для микросхем.
    pub sample: u32,
    /// Сколько идёт, мс.
    pub length: u32,
    /// С какого места повторяется, мс.
    pub again: u32,
    pub bitrate: u32,
    /// Какая карта Evo её сыграла бы: `EVO_CARD_...`; 0 — никакая.
    pub cards: u32,
    pub songs: u16,
    pub song: u16,
    pub instruments: u16,
    pub channels: u8,
    pub bits: u8,
    pub voices: u8,
    /// Перематывать нельзя.
    pub solid: bool,
    /// Громкость песни модуль ровняет сам, и это можно выключить: [`Tune::even`].
    pub leveled: bool,
    pub chip: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
    pub cover: Cover,
}
/// Текст в поле структуры: с нулём в конце, букву пополам не режем. Знаки управления текстом в названиях не нужны, а пробелы подряд,
/// которыми в старых музыкальных редакторах ровняли строку, — один пробел.
fn put(to: &mut [u8], text: &str) {
    let words: Vec<&str> = text.split(|sign: char| sign.is_whitespace() || sign.is_control()).filter(|word| !word.is_empty()).collect();
    let text = words.join(" ");
    let size = text.floor_char_boundary(to.len() - 1);
    to[..size].copy_from_slice(&text.as_bytes()[..size]);
}
impl Song {
    fn about(&self) -> music_about {
        let mut about = music_about {
            rate: self.rate,
            step: self.step,
            length: self.length,
            r#loop: self.again,
            bitrate: self.bitrate,
            cards: self.cards,
            sample: self.sample as u16,
            flags: if self.solid { 0 } else { MUSIC_CAN_SEEK as u16 } | if self.leveled { MUSIC_CAN_LEVEL as u16 } else { 0 },
            songs: self.songs,
            song: self.song,
            instruments: self.instruments,
            channels: self.channels,
            bits: self.bits,
            voices: self.voices,
            picture: match &self.cover {
                Cover::None => 0,
                Cover::Place(_, size) => *size as u32,
                Cover::Data(data) => data.len() as u32,
            },
            ..Default::default()
        };
        put(&mut about.chip, &self.chip);
        put(&mut about.title, &self.title);
        put(&mut about.artist, &self.artist);
        put(&mut about.album, &self.album);
        put(&mut about.year, &self.year);
        about
    }
}

/// Песня, которую умеет играть модуль.
pub trait Tune {
    /// Что это за песня. После [`Tune::turn`] спросят снова.
    fn song(&self) -> Song;
    /// Отдать в `out` следующий кусок: сколько удобно, обычно сотые доли секунды. `false` — песня кончилась.
    fn more(&mut self, source: &mut Source, out: &mut Out) -> Result<bool>;
    /// Перейти к этой миллисекунде. Ответ — куда попали: не всякий файл позволяет попасть точно.
    fn seek(&mut self, source: &mut Source, ms: u32) -> Result<u32>;
    /// Начать другую песню этого же файла.
    fn turn(&mut self, _source: &mut Source, _number: u32) -> Result {
        Err(Error::NO_OPERATION)
    }
    /// Ровнять ли громкость песни. Зовут перед [`Tune::seek`] и после [`Tune::turn`]; пока не позвали ни разу — ровнять. Нужно тем, у кого
    /// стоит [`Song::leveled`].
    fn even(&mut self, _on: bool) {}
    /// В прямом эфире началась другая песня? Спрашивают после каждого [`Tune::more`]; да — расскажут службе заново о [`Tune::song`].
    fn renewed(&mut self) -> bool {
        false
    }
    /// Файл для General Sound программа не дочитала, а ей уже нужно другое место: файл прислать снова и с самого начала.
    fn again(&mut self) {}
}
impl<T: Tune + ?Sized> Tune for Box<T> {
    fn song(&self) -> Song {
        (**self).song()
    }
    fn more(&mut self, source: &mut Source, out: &mut Out) -> Result<bool> {
        (**self).more(source, out)
    }
    fn seek(&mut self, source: &mut Source, ms: u32) -> Result<u32> {
        (**self).seek(source, ms)
    }
    fn turn(&mut self, source: &mut Source, number: u32) -> Result {
        (**self).turn(source, number)
    }
    fn even(&mut self, on: bool) {
        (**self).even(on);
    }
    fn renewed(&mut self) -> bool {
        (**self).renewed()
    }
    fn again(&mut self) {
        (**self).again();
    }
}

impl Job {
    /// Хотят только узнать о песне: играть её не будут.
    pub fn only_about(&self) -> bool {
        self.arg[0] == MUSIC_ABOUT
    }
    /// С какой частотой лучше сделать отсчёты, если своей у файла нет.
    pub fn rate(&self) -> u32 {
        if self.arg[1] == 0 { 44100 } else { self.arg[1].clamp(8000, 96000) }
    }
    /// На каких картах Evo можно играть: `EVO_CARD_...`. Нужной нет — модуль отдаёт отсчёты.
    pub fn cards(&self) -> u32 {
        if self.arg[0] == MUSIC_CHIPS { self.arg[2] } else { 0 }
    }
    /// Какую песню файла начать. `None` — главную: какая она, знает сам файл.
    pub fn number(&self) -> Option<u32> {
        (self.arg[3] != MUSIC_MAIN).then_some(self.arg[3])
    }
}

/// Сюда модуль складывает звук.
pub struct Out {
    bytes: Vec<u8>,
    levels: Vec<music_levels>,
    /// Байтов в кадре; 0 — это записи для микросхем.
    frame: usize,
    rate: u64,
    /// Сколько кадров или единиц времени прошло с места `base`, миллисекунды песни.
    done: u64,
    base: u32,
}
impl Out {
    fn new(song: &Song) -> Result<Out> {
        let one = if song.sample & 0xFF == AUDIO_S16 { 2 } else { 4 };
        let frame = if song.sample == 0 {
            0
        } else if song.sample & AUDIO_MONO != 0 {
            one
        } else {
            one * 2
        };
        let mut bytes = room(CODEC_SOUND_LIMIT as usize)?;
        bytes.clear();
        Ok(Out { bytes, levels: Vec::new(), frame, rate: u64::from(song.rate.max(1)), done: 0, base: 0 })
    }
    /// На какой миллисекунде песни мы сейчас.
    pub fn ms(&self) -> u32 {
        self.base + (self.done * 1000 / self.rate) as u32
    }
    /// Отсчёты по 16 битов: у стерео — левый, правый, левый…
    pub fn pcm16(&mut self, samples: &[i16]) {
        self.raw(bytes_of(samples));
    }
    /// Отсчёты по 32 бита: полная громкость — всё число.
    pub fn pcm32(&mut self, samples: &[i32]) {
        self.raw(bytes_of(samples));
    }
    /// Отсчёты дробными числами: полная громкость — от -1 до 1.
    pub fn float(&mut self, samples: &[f32]) {
        self.raw(bytes_of(samples));
    }
    fn raw(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
        self.done += (bytes.len() / self.frame.max(1)) as u64;
    }
    /// Запись в регистр микросхемы: `SOUND_AY0` и другие из `abi/evo_sound.h`.
    pub fn chip(&mut self, chip: u32, register: u8, value: u8) {
        self.bytes.extend_from_slice(&[chip as u8, register, value, 0]);
    }
    /// Сообщение синтезатору MIDI — целиком, с первого байта (0x80 и больше).
    pub fn midi(&mut self, message: &[u8]) {
        for three in message.chunks(3) {
            let byte = |at: usize| three.get(at).copied().unwrap_or(0);
            self.bytes.extend_from_slice(&[SOUND_MIDI as u8 + three.len() as u8, byte(0), byte(1), byte(2)]);
        }
    }
    /// До следующих записей пройдёт столько единиц времени.
    pub fn wait(&mut self, mut units: u32) {
        self.done += u64::from(units);
        while units > 0 {
            let now = units.min(0xFF_FFFF);
            let [low, middle, high, _] = now.to_le_bytes();
            self.bytes.extend_from_slice(&[SOUND_WAIT as u8, low, middle, high]);
            units -= now;
        }
    }
    /// Сейчас пойдёт файл для General Sound: столько байтов. Только MOD на четыре дорожки — на чужом карта виснет.
    pub fn module(&mut self, size: u32) {
        let [low, middle, high, _] = size.to_le_bytes();
        self.bytes.extend_from_slice(&[SOUND_GS_SIZE as u8, low, middle, high]);
    }
    /// Кусок этого файла; кратен трём байтам, кроме последнего.
    pub fn module_data(&mut self, data: &[u8]) {
        for three in data.chunks(3) {
            let byte = |at: usize| three.get(at).copied().unwrap_or(0);
            self.bytes.extend_from_slice(&[SOUND_GS_FILE as u8, byte(0), byte(1), byte(2)]);
        }
    }
    /// Файл весь — или уже у карты: пусть играет с этой позиции, с нуля.
    pub fn module_play(&mut self, position: u8, speed: u8, tempo: u8) {
        self.bytes.extend_from_slice(&[SOUND_GS_PLAY as u8, position, speed, tempo]);
    }
    /// Громкость голосов с этого места песни: по ней рисуют столбики.
    pub fn levels(&mut self, voices: &[u8]) {
        let count = voices.len().min(MUSIC_VOICES as usize);
        let mut one = music_levels { at: self.ms(), count: count as u8, ..Default::default() };
        one.level[..count].copy_from_slice(&voices[..count]);
        self.levels.push(one);
    }
    fn start(&mut self, ms: u32) {
        self.bytes.clear();
        self.levels.clear();
        (self.base, self.done) = (ms, 0);
    }
    /// Отдать накопленное службе. Ответ — её приказ.
    fn flush(&mut self, host: &Service, job: u32) -> Result<[u32; 4]> {
        if !self.levels.is_empty() {
            host.call(Call::new(CODEC_SOUND_LEVELS).args([job, 0, 0, 0]).send(bytes_of(&self.levels)))?;
            self.levels.clear();
        }
        let piece = if self.frame == 0 { size_of::<sound_item>() } else { self.frame };
        for part in self.bytes.chunks(CODEC_SOUND_LIMIT as usize / piece * piece) {
            let order = host.call(Call::new(CODEC_SOUND_PUT).args([job, 0, 0, 0]).send(part))?.ret;
            if order[0] != CODEC_GO {
                return Ok(order); // остальное — с прежнего места песни: оно уже не нужно
            }
        }
        self.bytes.clear();
        Ok([CODEC_GO, 0, 0, 0])
    }
}

/// Рассказать службе о песне. `false` — больше ничего не нужно.
fn tell(host: &Service, job: &Job, source: &mut Source, song: &Song, cover: bool) -> Result<bool> {
    if cover && !job.only_about() {
        let send = |part: &[u8]| host.call(Call::new(CODEC_SOUND_PICTURE).args([job.id, 0, 0, 0]).send(part)).map(drop);
        match &song.cover {
            Cover::None => {}
            Cover::Data(data) => data.chunks(16384).try_for_each(send)?,
            Cover::Place(at, size) => {
                source.seek(*at);
                let (mut left, mut part) = (*size, room::<u8>(16384)?);
                while left > 0 {
                    let got = source.read(&mut part[..left.min(16384)]);
                    if got == 0 {
                        break;
                    }
                    send(&part[..got])?;
                    left -= got;
                }
            }
        }
    }
    let answer = host.call(Call::new(CODEC_SOUND_HEAD).args([job.id, 0, 0, 0]).send(bytes_of(&[song.about()])))?;
    Ok(answer.ret[0] == 0)
}

fn play<T: Tune>(host: &Service, job: &Job, source: &mut Source, tune: Result<T>) -> Result {
    /// Столько накапливаем, прежде чем отдать: сотые доли секунды звука, а у записей для микросхем — не больше секунды с четвертью.
    const ENOUGH: usize = 8192;
    const LEVELS: usize = 64;
    let mut tune = tune?;
    let song = tune.song();
    // Обложку читаем в стороне от песни: место, где разборщик остановился, нужно ему нетронутым.
    let here = source.at();
    if !tell(host, job, source, &song, true)? {
        return Ok(());
    }
    if source.at() != here {
        source.seek(here);
    }
    let mut out = Out::new(&song)?;
    loop {
        let more = tune.more(source, &mut out)?;
        if tune.renewed() && !tell(host, job, source, &tune.song(), true)? {
            return Ok(());
        }
        let mut order = [CODEC_GO, 0, 0, 0];
        if !more || out.bytes.len() >= ENOUGH || out.levels.len() >= LEVELS {
            order = out.flush(host, job.id)?;
        }
        if !more && order[0] == CODEC_GO {
            // Песня кончилась. Ответ придёт, когда человек её перемотает, — или отказ, когда закроет.
            order = host.call(Call::new(CODEC_SOUND_END).args([job.id, 0, 0, 0]))?.ret;
        }
        if order[2] != 0 {
            tune.again();
        }
        let even = order[3] == 0;
        let at = match order {
            [CODEC_SEEK, ms, ..] => {
                tune.even(even);
                tune.seek(source, ms)?
            }
            [CODEC_SONG, number, ..] => {
                tune.turn(source, number)?;
                tune.even(even); // песня измерена заново, а выбор прежний
                tell(host, job, source, &tune.song(), false)?;
                0
            }
            _ => continue,
        };
        out.start(at);
        host.call(Call::new(CODEC_SOUND_AT).args([job.id, at, 0, 0]))?;
    }
}

/// Работать модулем формата звука, пока есть работа. `open` читает начало файла и готовит песню к игре.
pub fn sounds<T: Tune>(open: impl Fn(&Job, &mut Source) -> Result<T>) -> Result {
    let host = Host(Service::open("codec.sound")?);
    while let Some(job) = host.next()? {
        let mut source = Source::new(&host, &job);
        let tune = open(&job, &mut source);
        let done = play(&host.0, &job, &mut source, tune);
        host.done(job.id, source.health().and(done));
    }
    Ok(())
}
