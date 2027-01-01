//! Модуль формата «WAV и AIFF» (`abi/codec.h`): звук, записанный как есть. Программа без единого права: байты файла ей выдаёт служба
//! formats, отсчёты она отдаёт ей же. Вся связь со службой — в `os::codec`, подписи — в `common/tags.rs`; здесь только разбор.
//!
//! УСТРОЙСТВО ФАЙЛА. Оба формата — папка кусков: имя из четырёх букв, размер, содержимое. Нужны два: описание звука (`fmt ` в WAV,
//! `COMM` в AIFF) и сам звук (`data`, `SSND`). У WAV младший байт числа идёт первым, у AIFF — старший.
//!
//! ЗВУК бывает записан так: целые числа по 8, 16, 24 и 32 бита; дробные; A-law и µ-law — восемь битов вместо шестнадцати, где громкое
//! записано грубее тихого (телефония); ADPCM — четыре бита на отсчёт: хранится не сам звук, а насколько он изменился.
#![no_std]

#[path = "../../common/letters.rs"]
mod letters;
#[path = "../../common/mix.rs"]
mod mix;
#[path = "../../common/tags.rs"]
mod tags;

use os::{
    Error, Result,
    abi::*,
    alloc::{string::String, vec::Vec},
    codec::{Job, Out, Song, Source, Tune, room},
};

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

/// Как записан один отсчёт.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Целое число; у восьмибитного WAV тишина — 128, а не 0.
    Whole {
        big: bool,
        middle: bool,
    },
    /// Дробное: четыре или восемь байтов.
    Float {
        big: bool,
    },
    ALaw,
    MuLaw,
    /// ADPCM фирмы Intel (она же DVI, IMA).
    Ima,
    /// ADPCM фирмы Microsoft.
    Microsoft,
}

struct Wave {
    song: Song,
    kind: Kind,
    channels: usize,
    /// Байтов в кадре; у ADPCM — в блоке, который разбирается только целиком.
    block: usize,
    /// Кадров в блоке: у всех, кроме ADPCM, один.
    frames: usize,
    /// Где в файле звук, сколько его и сколько уже отдали, байтов.
    start: u64,
    size: u64,
    done: u64,
    bytes: Vec<u8>,
    whole: Vec<i32>,
    /// Пары множителей Microsoft ADPCM: первые семь — всегда одни, но файл может добавить свои.
    pairs: Vec<(i32, i32)>,
}

/// Число из байтов, старший — первым.
fn number(bytes: &[u8], big: bool) -> u32 {
    let one = |sum: u32, byte: &u8| sum << 8 | u32::from(*byte);
    if big { bytes.iter().fold(0, one) } else { bytes.iter().rev().fold(0, one) }
}
/// Частота в AIFF записана восьмидесятибитным дробным числом: порядок и 64 бита самого числа.
fn wide_float(bytes: &[u8]) -> u32 {
    let power = i32::from(u16::from_be_bytes([bytes[0] & 0x7F, bytes[1]])) - 16383;
    let value = number(&bytes[2..6], true);
    if (0..=31).contains(&power) { value >> (31 - power) } else { 0 }
}

fn open(_job: &Job, source: &mut Source) -> Result<Wave> {
    let mut head = [0; 12];
    source.exact(&mut head)?;
    let big = &head[..4] == b"FORM";
    let mut song = Song::default();
    let mut format: Option<(Kind, usize, usize, usize, usize)> = None; // вид, каналов, битов, байтов в блоке, кадров в блоке
    let mut sound = None;
    let mut pairs = Vec::new();
    // Куски могут идти в любом порядке, и подписи часто стоят после звука. Обходим все; размер куска дополнен до чётного.
    while source.at() + 8 <= source.size() {
        let mut part = [0; 8];
        source.exact(&mut part)?;
        let (begin, size) = (source.at(), u64::from(number(&part[4..], big)));
        match &part[..4] {
            b"fmt " | b"COMM" => {
                let mut text = [0; 64];
                let got = source.read(&mut text[..size.min(64) as usize]);
                format = Some(if big { describe_aiff(&text[..got], &mut song)? } else { describe_wav(&text[..got], &mut song, &mut pairs)? });
            }
            // Звук, который писали и не дописали, говорит о себе «ноль» или «сколько влезет»: берём до конца файла.
            b"data" => sound = Some((begin, if size == 0 || begin + size > source.size() { source.size() - begin } else { size })),
            b"SSND" => {
                let mut skip = [0; 8];
                source.exact(&mut skip)?;
                let skip = 8 + u64::from(number(&skip[..4], true));
                sound = Some((begin + skip, size.min(source.size() - begin).saturating_sub(skip)));
            }
            b"LIST" => names(source, begin + size, &mut song),
            b"NAME" | b"AUTH" => {
                let mut text = [0; 256];
                let got = source.read(&mut text[..size.min(256) as usize]);
                *(if &part[..4] == b"NAME" { &mut song.title } else { &mut song.artist }) = tags::unknown(&text[..got]);
            }
            b"id3 " | b"ID3 " => drop(tags::id3(source, &mut song)),
            _ => {}
        }
        source.seek(begin + size + (size & 1));
    }
    source.health()?;
    let ((kind, channels, bits, block, frames), (start, size)) = format.zip(sound).ok_or(Error::BAD_VALUE)?;
    let good = (1..=32).contains(&channels) && (1..=65536).contains(&block) && frames > 0 && (4000..=192_000).contains(&song.rate);
    if !good {
        return Err(Error::BAD_VALUE);
    }
    let count = size / block as u64 * frames as u64;
    song.length = (count * 1000 / u64::from(song.rate)) as u32;
    song.bitrate = (u64::from(song.rate) * block as u64 * 8 / frames as u64 / 1000) as u32;
    (song.channels, song.bits) = (channels as u8, bits as u8);
    song.sample = match kind {
        Kind::Float { .. } => AUDIO_F32,
        Kind::Whole { .. } if bits > 16 => AUDIO_S32,
        _ => AUDIO_S16,
    } | if channels == 1 { AUDIO_MONO } else { 0 };
    // Читаем кусками около двадцатой доли секунды, а ADPCM — по одному блоку.
    let portion = if frames > 1 { block } else { (song.rate as usize / 20).max(1) * block };
    let whole = room(portion / block * frames * channels)?;
    Ok(Wave { song, kind, channels, block, frames, start, size: size / block as u64 * block as u64, done: 0, bytes: room(portion)?, whole, pairs })
}

/// Кусок `fmt `: вид записи, каналы, частота, байтов в секунде, байтов в блоке, битов.
fn describe_wav(text: &[u8], song: &mut Song, pairs: &mut Vec<(i32, i32)>) -> Result<(Kind, usize, usize, usize, usize)> {
    if text.len() < 14 {
        return Err(Error::BAD_VALUE);
    }
    let short = |at: usize| text.get(at..at + 2).map_or(0, |two| number(two, false) as usize);
    let (mut code, channels, block, mut bits) = (short(0), short(2), short(12), short(14));
    song.rate = number(&text[4..8], false);
    if code == 0xFFFE {
        code = short(24); // «смотри дальше»: настоящий вид — в начале длинного имени
    }
    if code == 6 || code == 7 {
        bits = 8;
    }
    let plain = bits.div_ceil(8) * channels;
    let (kind, block, frames) = match code {
        1 if (1..=32).contains(&bits) => (Kind::Whole { big: false, middle: bits <= 8 }, plain, 1),
        3 if bits == 32 || bits == 64 => (Kind::Float { big: false }, plain, 1),
        6 => (Kind::ALaw, channels, 1),
        7 => (Kind::MuLaw, channels, 1),
        // В блоке Intel: на канал — четыре байта начала, дальше по два отсчёта в байте.
        0x11 if bits == 4 && channels > 0 && block > 4 * channels => (Kind::Ima, block, (block - 4 * channels) * 2 / channels / 8 * 8 + 1),
        // У Microsoft — семь байтов начала, и два отсчёта лежат прямо в нём.
        2 if bits == 4 && (1..=2).contains(&channels) && block > 7 * channels => {
            pairs.extend([(256, 0), (512, -256), (0, 0), (192, 64), (240, 0), (460, -208), (392, -232)]);
            for (at, pair) in text.get(22..).unwrap_or(&[]).chunks_exact(4).take(short(20)).enumerate() {
                let pair = (i32::from(i16::from_le_bytes([pair[0], pair[1]])), i32::from(i16::from_le_bytes([pair[2], pair[3]])));
                if at < pairs.len() { pairs[at] = pair } else { pairs.push(pair) }
            }
            (Kind::Microsoft, block, (block - 7 * channels) * 2 / channels + 2)
        }
        _ => return Err(Error::BAD_VALUE),
    };
    Ok((kind, channels, if frames > 1 { 0 } else { bits }, block, frames))
}

/// Кусок `COMM`: каналы, сколько кадров, битов, частота; у AIFC — ещё и вид записи.
fn describe_aiff(text: &[u8], song: &mut Song) -> Result<(Kind, usize, usize, usize, usize)> {
    if text.len() < 18 {
        return Err(Error::BAD_VALUE);
    }
    let (channels, mut bits) = (number(&text[..2], true) as usize, number(&text[6..8], true) as usize);
    song.rate = wide_float(&text[8..18]);
    let kind = match text.get(18..22).unwrap_or(b"NONE") {
        b"NONE" | b"twos" if (1..=32).contains(&bits) => Kind::Whole { big: true, middle: false },
        b"sowt" if (1..=32).contains(&bits) => Kind::Whole { big: false, middle: false },
        b"fl32" | b"FL32" => {
            bits = 32;
            Kind::Float { big: true }
        }
        b"fl64" | b"FL64" => {
            bits = 64;
            Kind::Float { big: true }
        }
        b"alaw" | b"ALAW" => Kind::ALaw,
        b"ulaw" | b"ULAW" => Kind::MuLaw,
        _ => return Err(Error::BAD_VALUE),
    };
    if matches!(kind, Kind::ALaw | Kind::MuLaw) {
        bits = 8;
    }
    Ok((kind, channels, bits, bits.div_ceil(8) * channels, 1))
}

/// Подписи WAV: в куске `LIST` вида `INFO` — ещё куски, имя поля и текст.
fn names(source: &mut Source, end: u64, song: &mut Song) {
    let mut kind = [0; 4];
    if source.read(&mut kind) < 4 || &kind != b"INFO" {
        return;
    }
    while source.at() + 8 <= end {
        let mut part = [0; 8];
        if source.read(&mut part) < 8 {
            return;
        }
        let (begin, size) = (source.at(), u64::from(number(&part[4..], false)));
        let to = match &part[..4] {
            b"INAM" => Some(&mut song.title),
            b"IART" => Some(&mut song.artist),
            b"IPRD" => Some(&mut song.album),
            b"ICRD" => Some(&mut song.year),
            _ => None,
        };
        // Подпись ID3 полнее и всегда в известной кодировке: стоит она раньше — слово за ней.
        if let Some(to) = to.filter(|to| to.is_empty()) {
            let mut text = [0; 256];
            let got = source.read(&mut text[..size.min(256) as usize]);
            *to = tags::unknown(&text[..got]);
        }
        source.seek(begin + size + (size & 1));
    }
    song.year = song.year.chars().take(4).collect::<String>();
}

/// A-law: знак, три разряда порядка, четыре — самого числа; чётные разряды перевёрнуты.
fn a_law(byte: u8) -> i16 {
    let byte = byte ^ 0x55;
    let (power, rest) = (u32::from(byte >> 4 & 7), i16::from(byte & 15) << 4);
    let value = if power == 0 { rest + 8 } else { (rest + 0x108) << (power - 1) };
    if byte & 0x80 != 0 { value } else { -value }
}
/// µ-law: то же, но перевёрнуты все разряды и к числу прибавлено 132, чтобы у тихого звука ступеньки были мельче.
fn mu_law(byte: u8) -> i16 {
    let byte = !byte;
    let value = (((i32::from(byte & 15) << 3) + 0x84) << (byte >> 4 & 7)) - 0x84;
    (if byte & 0x80 != 0 { -value } else { value }) as i16
}

/// Шаги Intel ADPCM: насколько меняется звук. Каждый следующий — на десятую долю больше.
const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230,
    253, 279, 307, //
    337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428,
    4871, 5358, 5894, //
    6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
/// Большое изменение — дальше шаги крупнее, маленькое — мельче.
const MOVES: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
/// То же у Microsoft: во сколько раз (в долях от 256) вырастет шаг.
const GROWS: [i32; 16] = [230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230];

impl Wave {
    /// Блок Intel ADPCM → отсчёты всех каналов вперемежку.
    fn ima(&mut self) {
        let channels = self.channels;
        for channel in 0..channels {
            let head = &self.bytes[channel * 4..];
            let mut value = i32::from(i16::from_le_bytes([head[0], head[1]]));
            let mut at = i32::from(head[2]).min(88);
            self.whole[channel] = value;
            for frame in 1..self.frames {
                // Каналы чередуются по четыре байта — по восемь отсчётов.
                let place = (frame - 1) / 8 * 4 * channels + channel * 4 + (frame - 1) % 8 / 2 + 4 * channels;
                let four = self.bytes[place] >> ((frame - 1) % 2 * 4) & 15;
                let step = STEPS[at as usize];
                let change =
                    (step >> 3) + if four & 4 != 0 { step } else { 0 } + if four & 2 != 0 { step >> 1 } else { 0 } + if four & 1 != 0 { step >> 2 } else { 0 };
                value = (if four & 8 != 0 { value - change } else { value + change }).clamp(-32768, 32767);
                at = (at + MOVES[usize::from(four & 7)]).clamp(0, 88);
                self.whole[frame * channels + channel] = value;
            }
        }
    }
    /// Блок Microsoft ADPCM: следующий отсчёт угадывается по двум прежним, а в файле — поправка к догадке.
    fn microsoft(&mut self) {
        let channels = self.channels;
        let short = |at: usize| i32::from(i16::from_le_bytes([self.bytes[at], self.bytes[at + 1]]));
        let mut state = [[0; 5]; 2]; // множители, шаг, последний и предпоследний отсчёты
        for (channel, state) in state.iter_mut().enumerate().take(channels) {
            let pair = self.pairs.get(usize::from(self.bytes[channel])).copied().unwrap_or((256, 0));
            let at = |number: usize| channels + (number * channels + channel) * 2;
            *state = [pair.0, pair.1, short(at(0)), short(at(1)), short(at(2))];
        }
        for (channel, state) in state.iter().enumerate().take(channels) {
            self.whole[channel] = state[4];
            self.whole[channels + channel] = state[3];
        }
        for at in 0..(self.frames - 2) * channels {
            let byte = self.bytes[7 * channels + at / 2];
            let four = i32::from(if at % 2 == 0 { byte >> 4 } else { byte & 15 });
            let [first, second, step, last, before] = &mut state[at % channels];
            let guess = (*last * *first + *before * *second) >> 8;
            let value = (guess + (if four > 7 { four - 16 } else { four }) * *step).clamp(-32768, 32767);
            (*before, *last) = (*last, value);
            *step = (GROWS[four as usize] * *step >> 8).max(16);
            self.whole[2 * channels + at] = value;
        }
    }
    /// Один отсчёт простого вида — числом на 32 бита, а дробный — битами `f32`.
    fn sample(kind: Kind, bytes: &[u8]) -> i32 {
        match kind {
            Kind::Whole { big, middle } => {
                let size = bytes.len() as u32 * 8;
                let value = number(bytes, big) << (32 - size);
                (if middle { value ^ 0x8000_0000 } else { value }) as i32
            }
            Kind::Float { big } if bytes.len() == 8 => {
                let mut eight = [0; 8];
                eight.copy_from_slice(bytes);
                let value = if big { f64::from_be_bytes(eight) } else { f64::from_le_bytes(eight) };
                (value as f32).to_bits() as i32
            }
            Kind::Float { big } => number(bytes, big) as i32,
            Kind::ALaw => i32::from(a_law(bytes[0])) << 16,
            _ => i32::from(mu_law(bytes[0])) << 16,
        }
    }
}

impl Tune for Wave {
    fn song(&self) -> Song {
        self.song.clone()
    }
    fn more(&mut self, source: &mut Source, out: &mut Out) -> Result<bool> {
        if source.at() != self.start + self.done {
            source.seek(self.start + self.done);
        }
        let want = (self.size - self.done).min(self.bytes.len() as u64) as usize;
        let got = source.read(&mut self.bytes[..want]) / self.block * self.block;
        if got == 0 {
            source.health()?;
            return Ok(false);
        }
        self.done += got as u64;
        let mut pcm = Vec::with_capacity(self.whole.len());
        if self.frames > 1 {
            if self.kind == Kind::Ima {
                self.ima()
            } else {
                self.microsoft()
            }
            pcm.extend(self.whole.chunks_exact(self.channels).flat_map(|frame| &frame[..self.channels.min(2)]).map(|value| *value as i16));
            out.pcm16(&pcm);
            return Ok(true);
        }
        let size = self.block / self.channels;
        let values = self.bytes[..got].chunks_exact(size).map(|bytes| Wave::sample(self.kind, bytes));
        if self.channels <= 2 {
            match self.song.sample & 0xFF {
                AUDIO_S16 => {
                    pcm.extend(values.map(|value| (value >> 16) as i16));
                    out.pcm16(&pcm);
                }
                AUDIO_S32 => {
                    self.whole.clear();
                    self.whole.extend(values);
                    out.pcm32(&self.whole);
                }
                _ => out.float(&values.map(|value| f32::from_bits(value as u32)).collect::<Vec<f32>>()),
            }
            return Ok(true);
        }
        // Больше двух каналов: сводим дробными числами, отдаём в том же виде, что обещали.
        let float = matches!(self.kind, Kind::Float { .. });
        let values: Vec<f32> = values.map(|value| if float { f32::from_bits(value as u32) } else { value as f32 / 2_147_483_648.0 }).collect();
        let both = values.chunks_exact(self.channels).flat_map(mix::two);
        match self.song.sample & 0xFF {
            AUDIO_S16 => out.pcm16(&both.map(|value| (value * 32767.0) as i16).collect::<Vec<i16>>()),
            AUDIO_S32 => out.pcm32(&both.map(|value| (value * 2_147_483_647.0) as i32).collect::<Vec<i32>>()),
            _ => out.float(&both.collect::<Vec<f32>>()),
        }
        Ok(true)
    }
    fn seek(&mut self, _source: &mut Source, ms: u32) -> Result<u32> {
        let frame = u64::from(ms) * u64::from(self.song.rate) / 1000;
        let block = (frame / self.frames as u64).min(self.size / self.block as u64);
        self.done = block * self.block as u64;
        Ok((block * self.frames as u64 * 1000 / u64::from(self.song.rate)) as u32)
    }
}
