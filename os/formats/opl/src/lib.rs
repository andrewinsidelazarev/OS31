//! Модуль формата «Музыка OPL» (`abi/codec.h`). Программа без единого права: байты файла ей выдаёт служба formats, звук она отдаёт ей же. Связь
//! со службой — в `os::codec`.
//!
//! OPL — семья микросхем Yamaha, которыми звучали Sound Blaster, MSX и игровые автоматы. Файлы VGM, DRO и IMF — не ноты и не звук, а запись того,
//! что игра писала в регистры микросхемы и сколько ждала. Путь от файла до звука:
//!   `vgm`, `dro`, `imf` — виды файлов; `moon` — песни MoonBlaster, в них ноты: из них мы сами делаем такую же запись;
//!   `score`  — то, что у всех общее: следующая команда песни;
//!   `regs`   — что значат регистры: голоса, операторы, клавиши;
//!   `fm`     — из регистров — звук; `waves` — волны OPL4; `adpcm` — записанный звук Y8950;
//!   `chips`  — звуковая плата: все микросхемы песни вместе;
//!   `sketch` — что звучит и насколько громко, без самого звука: для столбиков и для выравнивания громкости;
//!   `card`   — перевод записей для настоящей карты Evo.
//!
//! ЛИЦЕНЗИЯ. Арифметика микросхем — из библиотеки ymfm Аарона Джайлса (BSD-3-Clause): файл LICENSE.ymfm рядом.
#![no_std]

#[path = "../../common/adpcm.rs"]
mod adpcm;
#[path = "../../common/codes.rs"]
mod codes;
#[path = "../../common/inflate.rs"]
mod inflate;
#[path = "../../common/letters.rs"]
mod letters;
#[path = "../../common/loud.rs"]
mod loud;
#[path = "../../common/smooth.rs"]
#[allow(dead_code)]
mod smooth;
#[path = "../../common/tags.rs"]
#[allow(dead_code)]
mod tags;
#[path = "../../common/yamaha.rs"]
mod yamaha;

mod card;
mod chips;
mod dro;
mod fm;
mod imf;
mod moon;
mod regs;
mod score;
mod sketch;
mod vgm;
mod waves;

use card::Card;
use chips::{Board, Kind, names, shares};
use loud::Meter;
use os::{
    Error, Result,
    abi::*,
    alloc::{vec, vec::Vec},
    codec::{Job, Out, Song, Source, Tune, room},
    float,
};
use score::{Place, Score, Step};
use sketch::Sketch;

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

/// Больше таких файлов не бывает, даже распакованных.
const LIMIT: usize = 16 << 20;
/// И дольше стольких секунд песен не бывает.
const LONGEST: u32 = 3 * 3600;
/// Песня, которая повторяется, играет с места повтора ещё столько секунд и плавно стихает.
const FADE: u32 = 8;
/// А у той, что не повторяется, последние ноты отзвучат не дольше этого.
const TAIL: u32 = 2;

/// Распаковать gzip: в нём лежат почти все VGM, как бы их ни назвали.
fn unpack(data: &[u8]) -> Result<Vec<u8>> {
    let bad = Error::BAD_VALUE;
    let (&flags, size) = (data.get(3).ok_or(bad)?, data.last_chunk().ok_or(bad)?);
    let mut rest = data.get(10..).ok_or(bad)?;
    if flags & 4 != 0 {
        rest = rest.get(2 + score::half(rest, 0)..).ok_or(bad)?; // добавочные поля
    }
    for _ in 0..(flags >> 3 & 1) + (flags >> 4 & 1) {
        rest = score::text(rest).1; // имя файла и примечание
    }
    if flags & 2 != 0 {
        rest = rest.get(2..).ok_or(bad)?;
    }
    let mut out = room::<u8>((u32::from_le_bytes(*size) as usize).min(LIMIT))?; // размер стоит в самом конце
    let mut at = 0;
    inflate::inflate(&mut codes::Bits::new(rest), |byte| {
        if let Some(place) = out.get_mut(at) {
            *place = byte;
            at += 1;
        }
        at < out.len()
    })?;
    out.truncate(at);
    Ok(out)
}

struct Music {
    score: Score,
    place: Place,
    /// Единиц времени до следующей команды.
    wait: u32,
    now: u32,
    /// Команды кончились, и повторять песню не с чего.
    over: bool,
    /// Где кончаются команды и где — сама песня.
    total: u32,
    end: u32,
    /// Единиц времени в шаге наброска и сколько их прошло с последнего.
    grid: u32,
    passed: u32,
    sketches: Vec<Sketch>,
    /// Голоса, которые в песне звучат: по числу на микросхему.
    used: Vec<u64>,
    /// Докуда песня заполнит память каждой микросхемы: ОЗУ и ПЗУ.
    needs: Vec<[usize; 2]>,
    /// Какой микросхеме нужны звуки из её ПЗУ, а в файле их нет.
    rom: Option<usize>,
    /// Шагов подряд, когда после конца команд ничего не слышно.
    quiet: u32,
    // Играет что-то одно: микросхемы из чисел или карта Evo.
    board: Option<Board>,
    card: Option<Card>,
    /// Карта ещё не знает, что стоит в регистрах.
    news: bool,
    song: Song,
    sound: Vec<[f32; 2]>,
}

fn open(job: &Job, source: &mut Source) -> Result<Music> {
    source.seek(0);
    let mut data = source.rest(LIMIT as u64)?;
    if data.starts_with(&[0x1F, 0x8B]) {
        data = unpack(&data)?;
    }
    let bad = Error::BAD_VALUE;
    let score = match job.format.as_str() {
        "dro" => dro::read(data).ok_or(bad)?,
        "imf" => imf::read(data, job.name.to_ascii_lowercase().ends_with(".wlf")).ok_or(bad)?,
        "mwm" | "mfm" => {
            let kit = match moon::kit(&data).map(|name| source.own(&name)) {
                Some(Ok(mut kit)) => Some(kit.rest(LIMIT as u64)?),
                // О песне можно рассказать и без её набора звуков, а сыграть — нет.
                Some(Err(why)) if !job.only_about() => return Err(if why == Error::NOT_FOUND { Error::NO_MEDIA } else { why }),
                _ => None,
            };
            moon::read(data, kit.as_deref())?
        }
        _ => vgm::read(data).ok_or(bad)?,
    };
    let mut music = Music::new(score);
    let plays = music.score.parts.iter().map(|part| part.kind).collect::<Vec<Kind>>();
    let (odd, gain) = music.scan(!job.only_about());
    if music.total == 0 {
        return Err(Error::BAD_VALUE); // одни записи и ни одного ожидания: играть нечего
    }
    music.song.cards = match plays[..] {
        [Kind::Opl3 | Kind::Opl | Kind::Opl2] => EVO_CARD_OPL3,
        [Kind::Opl4] if !odd => EVO_CARD_OPL4,
        [Kind::MsxAudio] if !odd => EVO_CARD_OPL3,
        [Kind::Opl, Kind::Opl] | [Kind::Opl2, Kind::Opl2] if !odd => EVO_CARD_OPL3,
        _ => 0,
    };
    if music.song.cards & job.cards() != 0 {
        (music.song.rate, music.song.step) = (music.score.units, music.score.step);
        music.card = Some(Card::new(plays[0], plays.len() > 1));
    } else {
        (music.song.rate, music.song.sample, music.song.leveled) = (job.rate(), AUDIO_F32, true);
        if !job.only_about() {
            let mut board = Board::new(&music.score.parts, &music.needs, job.rate())?;
            board.gain(gain);
            if let Some(chip) = music.rom {
                // Звуки из ПЗУ OPL4 есть на настоящей карте, а нам их надо откуда-то взять.
                let mut rom = source.own("rom").map_err(|why| if why == Error::NOT_FOUND { Error::NO_MEDIA } else { why })?;
                board.stock(chip, rom.rest(waves::Memory::RAM.into())?);
            }
            music.board = Some(board);
        }
    }
    Ok(music)
}

impl Music {
    fn new(score: Score) -> Music {
        let grid = (score.units / 100).max(1);
        let sketches = Music::blank(&score, grid);
        let song = Song {
            chip: names(&score.parts),
            title: score.title.clone(),
            artist: score.artist.clone(),
            album: score.album.clone(),
            year: score.year.clone(),
            ..Song::default()
        };
        let (place, needs) = (score.start(), vec![[0; 2]; score.parts.len()]);
        Music {
            score,
            place,
            wait: 0,
            now: 0,
            over: false,
            total: 0,
            end: u32::MAX,
            grid,
            passed: 0,
            sketches,
            used: Vec::new(),
            needs,
            rom: None,
            quiet: 0,
            board: None,
            card: None,
            news: true,
            song,
            sound: Vec::new(),
        }
    }
    fn blank(score: &Score, grid: u32) -> Vec<Sketch> {
        score.parts.iter().map(|part| Sketch::new(part, grid as f32 / score.units as f32)).collect()
    }
    fn restart(&mut self) {
        (self.place, self.wait, self.now, self.over) = (self.score.start(), 0, 0, false);
        (self.passed, self.quiet, self.news) = (0, 0, true);
        self.sketches = Music::blank(&self.score, self.grid);
        if let Some(board) = &mut self.board {
            board.reset();
        }
    }
    /// Пробежать песню молча: сколько она идёт, откуда повторяется и на сколько её усилить. Ответ — нет ли в ней того, чего карта не сыграет, и
    /// само усиление. `measure` — надо ли его считать.
    fn scan(&mut self, measure: bool) -> (bool, f32) {
        let again = self.score.again.take(); // пробегаем один раз
        let (mut again_at, mut odd, mut stocked) = (None, false, false);
        let mut meter = Meter::new(self.score.units / self.grid);
        while !self.over {
            if self.now >= self.score.units * LONGEST {
                self.score.commands.end = self.place.at;
                break;
            }
            if self.wait == 0 {
                if Some(self.place.at) == again {
                    again_at.get_or_insert(self.now);
                }
                let step = self.command(None);
                self.count(&step);
                odd |= match step {
                    // Ударные у карты одни на обе половины, а записанного звука у неё нет.
                    Step::Write(chip, _, 0xBD, value) => chip != 0 && value & 0x20 != 0,
                    Step::Write(chip, _, 7, value) => self.score.parts[usize::from(chip)].kind == Kind::MsxAudio && value & 0x80 != 0,
                    Step::Load(_, rom, ..) => {
                        stocked |= rom;
                        !rom
                    }
                    _ => false,
                };
                continue;
            }
            let time = self.wait.min(self.grid - self.passed);
            self.advance(time, measure);
            if measure && self.passed == 0 {
                let parts = &self.score.parts;
                let sum = self.sketches.iter().enumerate().fold((0.0, [0.0; 2]), |(power, peaks), (i, sketch)| {
                    let one = sketch.power(shares(parts, i));
                    (power + one.0, [peaks[0] + one.1[0], peaks[1] + one.1[1]])
                });
                // Поправки сверены с полутора сотнями настоящих песен: на слух они на 1,7 дБ тише своей мощности, а голоса почти никогда не
                // складываются пик в пик. Что всё-таки сложится, прижмёт ограничитель.
                meter.add(sum.0 * 0.68, sum.1[0].max(sum.1[1]) * 0.63, 1);
            }
        }
        self.total = self.now;
        // Повтор короче десятой доли секунды — ошибка в файле.
        let again_at = again_at.filter(|at| self.total - at >= self.score.units / 10);
        self.score.again = again.filter(|_| again_at.is_some());
        self.end = self.total.saturating_add(self.score.units * if again_at.is_some() { FADE } else { TAIL });
        self.used = self.sketches.iter().map(|sketch| sketch.used).collect();
        self.rom = self.sketches.iter().position(|sketch| sketch.rom).filter(|_| !stocked);
        self.song.voices = self.used.iter().map(|used| used.count_ones()).sum::<u32>().min(MUSIC_VOICES) as u8;
        self.song.length = self.ms(if again_at.is_some() { self.end } else { self.total });
        self.song.again = again_at.map_or(0, |at| self.ms(at));
        self.restart();
        (odd, meter.gain())
    }
    /// Сколько памяти микросхемы нужно этой команде.
    fn count(&mut self, step: &Step) {
        let (chip, part, end) = match step {
            Step::Load(chip, rom, place, data) => (chip, usize::from(*rom), place.saturating_add(data.len())),
            // Через этот регистр OPL4 пишет в своё ОЗУ по байту, и куда — видно только ей: берём его целиком.
            Step::Write(chip, 2, 6, _) => (chip, 0, usize::MAX),
            _ => return,
        };
        let chip = usize::from(*chip);
        if let Some(need) = self.needs.get_mut(chip) {
            need[part] = need[part].max(end.min(self.score.parts[chip].kind.memory()[part]));
        }
    }
    fn ms(&self, time: u32) -> u32 {
        (u64::from(time) * 1000 / u64::from(self.score.units)) as u32
    }
    /// Выполнить следующую команду песни.
    fn command(&mut self, out: Option<&mut Out>) -> Step {
        let step = self.score.next(&mut self.place);
        match &step {
            Step::Wait(time) => self.wait = *time,
            &Step::Write(chip, half, register, value) => {
                let chip = usize::from(chip);
                let Some(sketch) = self.sketches.get_mut(chip) else { return Step::Wait(0) }; // второй микросхемы в песне нет
                sketch.set(half, register, value);
                if let Some(board) = &mut self.board {
                    board.set(chip, half, register, value);
                }
                if let (Some(card), Some(out)) = (&mut self.card, out) {
                    card.set(out, &self.sketches, chip, half, register, value);
                }
            }
            Step::Load(chip, rom, place, data) => {
                if let Some(board) = &mut self.board {
                    board.load(usize::from(*chip), *rom, *place, &self.score.data[data.clone()]);
                }
            }
            Step::End => match self.score.turn() {
                Some(place) => self.place = place,
                None => self.over = true,
            },
        }
        step
    }
    /// Прошло `time` единиц времени.
    fn advance(&mut self, time: u32, measure: bool) {
        self.now += time;
        self.wait = self.wait.saturating_sub(time);
        self.passed += time;
        if self.passed >= self.grid {
            self.passed = 0;
            if measure {
                self.sketches.iter_mut().for_each(Sketch::pass);
            }
        }
    }
    /// Во сколько раз песня в этот миг тише, чем была: в конце она стихает.
    fn part(&self, now: u32) -> f32 {
        let last = self.score.again.is_some() && now > self.total;
        if last { self.end.saturating_sub(now) as f32 / (self.end - self.total) as f32 } else { 1.0 }
    }
    /// Сыграть один шаг наброска или до `goal`: что раньше.
    fn play(&mut self, goal: u32, mut out: Option<&mut Out>) {
        let goal = goal.min(self.now + self.grid - self.passed);
        let from = self.now;
        self.sound.clear();
        while self.now < goal {
            if self.wait == 0 && !self.over {
                self.command(out.as_deref_mut());
                continue;
            }
            let time = if self.over { goal - self.now } else { self.wait.min(goal - self.now) };
            if let Some(board) = &mut self.board {
                let frame = |at: u32| (u64::from(at) * u64::from(board.rate) / u64::from(self.score.units)) as usize;
                let (start, count) = (self.sound.len(), frame(self.now + time) - frame(self.now));
                self.sound.resize(start + count, [0.0; 2]);
                board.play(&mut self.sound[start..]);
            } else if let (Some(card), Some(out)) = (&mut self.card, out.as_deref_mut()) {
                card.wait(out, time);
            }
            self.advance(time, true);
        }
        let (was, now) = (self.part(from), self.part(goal));
        let silent = if let Some(board) = &mut self.board {
            board.finish(&mut self.sound);
            let step = (now - was) / self.sound.len().max(1) as f32;
            for (i, sides) in self.sound.iter_mut().enumerate().filter(|_| was < 1.0 || now < 1.0) {
                *sides = sides.map(|side| side * (was + step * i as f32));
            }
            self.sound.iter().flatten().all(|side| side.abs() < 1e-4)
        } else {
            if let (Some(card), Some(out)) = (&mut self.card, out) {
                let steps = if now < 1.0 { float::power_decibels(now * now) / -0.75 } else { 0.0 };
                card.fade(out, &self.sketches, steps.min(63.0) as u8);
            }
            self.sketches.iter().all(Sketch::silent)
        };
        self.quiet = if silent && self.over { self.quiet + 1 } else { 0 };
    }
}

impl Tune for Music {
    fn song(&self) -> Song {
        self.song.clone()
    }
    fn more(&mut self, _source: &mut Source, out: &mut Out) -> Result<bool> {
        if self.now >= self.end || self.quiet > 5 {
            return Ok(false);
        }
        if let Some(card) = self.card.as_mut().filter(|_| core::mem::take(&mut self.news)) {
            card.all(out, &self.sketches);
        }
        self.play(self.end, Some(out));
        let levels: Vec<u8> = self.sketches.iter().zip(&self.used).flat_map(|(sketch, &used)| sketch.levels(used)).collect();
        out.levels(&levels);
        out.float(self.sound.as_flattened());
        Ok(true)
    }
    fn even(&mut self, on: bool) {
        if let Some(board) = &mut self.board {
            board.even(on);
        }
    }
    fn seek(&mut self, _source: &mut Source, ms: u32) -> Result<u32> {
        // Огибающие и дрожь зависят от всего, что было раньше, поэтому идём с самого начала. Звук при этом не нужен, кроме последних
        // сотых долей секунды: за них ноты успеют набрать громкость.
        let goal = ((u64::from(ms) * u64::from(self.score.units) / 1000) as u32).min(self.end);
        let near = goal.saturating_sub(self.score.units / 16);
        self.restart();
        while self.now < near && !self.over {
            if self.wait == 0 {
                self.command(None);
            } else {
                self.advance(self.wait.min(self.grid - self.passed).min(near - self.now), true);
            }
        }
        if let Some(board) = &mut self.board {
            board.settle(&self.sketches);
        }
        while self.now < goal {
            self.play(goal, None);
        }
        Ok(self.ms(self.now))
    }
}
