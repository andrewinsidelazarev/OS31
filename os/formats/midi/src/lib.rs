//! Модуль формата MIDI (`abi/codec.h`). Программа без единого права: байты песни и банка инструментов ей выдаёт служба formats, отсчёты она
//! отдаёт ей же.
//!
//! MIDI — НЕ ЗВУК, а ноты: «третий канал, нажать до первой октавы». Какой инструмент их сыграет, решает тот, кто играет, поэтому нужен
//! банк — записи настоящих инструментов. Берём его из `SYSTEM31/SOUNDFONTS` (строка `file` в `format.txt`): положите туда свой, и песни
//! зазвучат иначе.
//!   `smf` — разбирает файл песни: события всех дорожек по порядку; `rcp` — то же для песен программы Recomposer;
//!   `bank` — банк SoundFont 2: какую запись играть для какой ноты;
//!   `channel`, `play` — ход песни: ручки, педали, ноты; `voice` — одна звучащая запись;
//!   `effects` — реверберация, хорус и эхо; `limit` — чтобы громкие места не хрипели;
//!   `card` — та же песня, но играет её синтезатор на звуковой карте Evo: ноты отдаём ему, и банк не нужен.
//!
//! ГРОМКОСТЬ И ПЕРЕМОТКА. Пока песня открывается, мы проходим её всю молча: голоса живут как настоящие, но отсчётов не делаем. Так узнаём, где
//! она на самом деле кончается и насколько громкая, — и усиление выбираем одно на всю песню. По дороге каждые несколько секунд запоминаем
//! всё состояние: перемотка берёт ближайшее запомненное место и проходит остаток так же молча. Ноты, начатые раньше, продолжают звучать.
//!
//! ОТКУДА ЭТО. Правила формата — из описания SoundFont 2.04; тонкости, которых в нём нет, найдены на наших же песнях, когда мы писали такой
//! проигрыватель для платы VDAC4. Реверберация — Freeverb, программа Jezar, отдана всем.
#![no_std]

#[path = "../../common/letters.rs"]
mod letters;
#[path = "../../common/loud.rs"]
#[allow(dead_code)] // ограничитель у нас свой
mod loud;
#[path = "../../common/tags.rs"]
#[allow(dead_code)] // подписей в файле нет, нужна только угадка кодировки
mod tags;

mod bank;
mod card;
mod channel;
mod effects;
mod limit;
mod loops;
mod play;
mod rcp;
mod smf;
mod song;
mod voice;

use card::Speaker;
use os::{
    Error, Result,
    abi::{AUDIO_F32, EVO_CARD_MIDI},
    alloc::{boxed::Box, string::String, vec::Vec},
    codec::{Job, Out, Song, Source},
    float,
};
use play::Player;
use smf::{Score, UNITS};
use song::{TAIL, Tune};

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

/// Файлов MIDI больше этого не бывает: песня на пять минут — это десятки килобайтов.
const LARGEST: u64 = 16 << 20;

struct Music {
    /// Файл целиком: из него берём другие его песни. У обычного файла песня одна, и тогда здесь пусто.
    data: Vec<u8>,
    rate: u32,
    song: Song,
    // Играет что-то одно: наш синтезатор или синтезатор карты Evo.
    tune: Option<Box<Tune>>,
    card: Option<Speaker>,
    /// Играть просят на карте.
    on_card: bool,
}

fn open(job: &Job, source: &mut Source) -> Result<Music> {
    source.seek(0);
    let data = source.rest(LARGEST)?;
    let number = job.number().unwrap_or(0);
    let score = Score::read(&data, number)?;
    let song = Song { rate: job.rate(), sample: AUDIO_F32, songs: score.songs, ..Song::default() };
    let on_card = job.cards() & EVO_CARD_MIDI != 0;
    let mut music = Music { data: Vec::new(), rate: job.rate(), song, tune: None, card: None, on_card };
    if score.songs > 1 {
        music.data = data;
    }
    match job.only_about() {
        true => music.about(&score, number),
        false => music.start(source, score, number)?,
    }
    Ok(music)
}

impl Music {
    /// Что видно и без банка инструментов.
    fn about(&mut self, score: &Score, number: u32) {
        let title = if score.title.eq_ignore_ascii_case("untitled") { "" } else { &score.title };
        (self.song.song, self.song.title) = (number as u16, String::from(title));
        self.song.length = score.end / (UNITS / 1000) + (TAIL * 1000.0) as u32;
        self.song.again = score.again / (UNITS / 1000);
        self.song.cards = EVO_CARD_MIDI;
    }
    fn start(&mut self, source: &mut Source, score: Score, number: u32) -> Result {
        self.about(&score, number);
        if self.on_card {
            let speaker = Speaker::new(score);
            speaker.tell(&mut self.song);
            self.card = Some(speaker);
            return Ok(());
        }
        // Без банка играть нечем. Про такой отказ программа скажет человеку, что положить и куда.
        let mut bank = source.own("bank").map_err(|why| if why == Error::NOT_FOUND { Error::NO_MEDIA } else { why })?;
        let tune = Tune::open(score, &mut bank, self.rate)?;
        let player = &tune.player;
        self.song.length = (tune.end * 1000 / u64::from(self.rate)) as u32;
        self.song.leveled = true;
        (self.song.voices, self.song.instruments) = (player.heard.count_ones() as u8, player.sets.len() as u16);
        self.song.chip = player.bank.name.chars().take(31).collect();
        self.tune = Some(Box::new(tune));
        Ok(())
    }
}

/// Столбики каналов: громкость от 0 до 255.
fn levels(player: &Player, gain: f32) -> impl Iterator<Item = u8> {
    /// Один канал тише всей песни: во весь столбик — когда он звучит на четверть полной громкости.
    const TALL: f32 = 4.0 * 255.0;
    let powers = player.powers();
    (0..16).filter(|channel| player.heard >> channel & 1 != 0).map(move |channel| (float::sqrt(powers[channel]) * gain * TALL).min(255.0) as u8)
}

impl os::codec::Tune for Music {
    fn song(&self) -> Song {
        self.song.clone()
    }
    fn more(&mut self, _source: &mut Source, out: &mut Out) -> Result<bool> {
        if let Some(card) = &mut self.card {
            return Ok(card.more(out));
        }
        let Some(tune) = &mut self.tune else { return Ok(false) };
        out.levels(&levels(&tune.player, tune.gain()).collect::<Vec<u8>>());
        let mut left = self.rate / 100;
        while left > 0 {
            let sound = tune.more()?;
            if sound.is_empty() {
                return Ok(false);
            }
            left = left.saturating_sub(sound.len() as u32);
            out.float(sound.as_flattened());
        }
        Ok(true)
    }
    fn even(&mut self, on: bool) {
        if let Some(tune) = &mut self.tune {
            tune.plain = !on;
        }
    }
    fn seek(&mut self, _source: &mut Source, ms: u32) -> Result<u32> {
        let ms = ms.min(self.song.length);
        if let Some(card) = &mut self.card {
            card.seek(ms);
        }
        if let Some(tune) = &mut self.tune {
            tune.seek(u64::from(ms) * u64::from(self.rate) / 1000)?;
        }
        Ok(ms)
    }
    fn turn(&mut self, source: &mut Source, number: u32) -> Result {
        if number >= self.song.songs.into() {
            return Err(Error::BAD_VALUE);
        }
        if self.data.is_empty() {
            return self.seek(source, 0).map(drop);
        }
        let score = Score::read(&self.data, number)?;
        self.tune = None; // прежний банк освобождает место новому
        self.start(source, score, number)
    }
}
