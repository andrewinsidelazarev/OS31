//! Служба formats: форматы файлов для всей ОС (`abi/formats.h`).
//!
//! | интерфейс | кому | что даёт |
//! |---|---|---|
//! | `formats` | всем | что это за файл, какие форматы есть |
//! | `picture` | программам | картинка из файла — готовыми точками (`abi/picture.h`) |
//! | `text` | программам | текст из файла — в UTF-8 (`abi/text.h`) |
//! | `music` | программам | звук из файла: отсчёты или записи для микросхем (`abi/music.h`) |
//! | `archive` | службе archives | файлы из архива (`abi/archive.h`) |
//! | `video` | программам | кадр и звук по номеру (`abi/video.h`) |
//! | `codec.picture`, `codec.text`, `codec.sound`, `codec.archive`, `codec.video` | модулям форматов | работа для них (`abi/codec.h`) |
//!
//! САМА СЛУЖБА НИ ОДНОГО ФОРМАТА НЕ РАЗБИРАЕТ. Разбирает МОДУЛЬ ФОРМАТА — отдельная программа без прав, которая лежит на диске в
//! папке `SYSTEM31/FORMATS`. Служба узнаёт, что за файл (`registry.rs`), запускает нужный модуль, выдаёт ему байты файла и принимает
//! готовое. Разборщик чужих файлов — самое опасное место любой ОС: файл мог сделать кто угодно. Поэтому он и вынесен в программу,
//! которой нельзя ничего: сломает её испорченная картинка — клиент услышит «сбой модуля», а остальная ОС этого не заметит.
//!
//! КАК ИДЁТ ОДНА КАРТИНКА.
//! ```text
//! программа ──PICTURE_OPEN(путь)──▶ formats            вызов остаётся без ответа, пока картинка не готова
//!                                   │ начало файла → какой формат → какой модуль; модуля нет — запустить
//!        модуль ──CODEC_NEXT──────▶ │ «вот работа»
//!        модуль ──CODEC_READ──────▶ │ байты файла, сколько раз понадобится
//!        модуль ──CODEC_PICTURE_…─▶ │ размер и строки точек: они сразу ложатся в память программы
//!        модуль ──CODEC_DONE──────▶ │
//! программа ◀──размер───────────────┘
//! ```
//! Служба работает в один поток и никого не зовёт сама (кроме `files`, а байты файлов читают потоки `reader.rs`): ей только приходят вызовы — от программ и от модулей.
//! Поэтому зависнуть в ожидании она не может, а модуль, который думает слишком долго, снимает по часам.
//!
//! ПЕСНЯ отличается от картинки одним: она не кончается ответом на `MUSIC_OPEN`. Модуль занят ею, пока её слушают, и всё это время
//! звук течёт через службу (`song.rs`). Поэтому для второй песни того же формата запускается второй такой же модуль. АРХИВ (`pack.rs`) — такая же
//! долгая работа: модуль занят им, пока он открыт.
#![no_std]

mod ahead;
mod live;
mod pack;
mod reader;
mod registry;
mod song;
mod video;

use core::time::Duration;
use live::Live;
use os::{
    Error, Launch, Message, Mutex, Port, Process, Request, Result,
    abi::*,
    alloc::{boxed::Box, collections::VecDeque, format, string::String, sync::Arc, vec, vec::Vec},
    files::{File, Files},
};
use pack::Pack;
use reader::{Opened, Reader};
use registry::Registry;
use song::Song;

os::program!(main);

/// Столько модуль живёт без работы: потом ему говорят закончиться, и его память возвращается ОС.
const IDLE: u64 = 15_000_000;
/// Столько чтец архивов ждёт следующей просьбы.
const READER_STAYS: Duration = Duration::from_secs(2);
/// Столько ждём первого слова от только что запущенного модуля.
const START: u64 = 10_000_000;
/// Столько самое большее идёт одна работа: программы ждут картинку не дольше.
const LONGEST: u64 = 120_000_000;
/// Больше этого готовая картинка не бывает, байтов.
const PICTURE_MOST: usize = 16 << 20;
/// Больше этого не бывает звук, который программа прислала целиком из своей памяти.
const DATA_MOST: usize = 32 << 20;
/// Столько одинаковых модулей работает сразу: каждый играет свою песню.
const TWINS: usize = MUSIC_LIMIT as usize + 1;

/// Запущенный модуль формата.
struct Worker {
    /// Папка модуля на диске: по ней работа находит своего исполнителя.
    module: String,
    /// Номер его процесса: слушаем только те процессы, которые запустили сами.
    process: u32,
    handle: Process,
    /// Номер его связи с нами; 0 — он ещё ни разу не позвал.
    client: u32,
    /// Его вызов «дай работу», на который ещё нечем ответить.
    waiting: Option<Request>,
    /// С какого времени он запускается, ждёт работу или делает её.
    since: u64,
    /// Какую работу он сейчас делает.
    job: Option<u32>,
    /// С какого времени его работа никому не нужна (программа ушла), а он за новой всё не приходит; 0 — такого нет.
    alone: u64,
}

/// Откуда брать байты файла.
enum Source {
    File(Arc<File<'static>>),
    /// Файл целиком лежит в памяти клиента — в данных его вызова, на который мы ещё не ответили.
    Data,
    /// Файл целиком лежит у нас: на вызов программы мы ответим раньше, чем песня кончится, и брать его там будет уже нельзя.
    Memory(Vec<u8>),
    /// Прямой эфир: байты приносит программа, и конца им нет.
    Live(Live),
    /// Файл, который программа приносит кусками. Когда он будет здесь весь, это станет `Memory`, а до тех пор модулю его не даём.
    Gather(Vec<u8>),
}
#[derive(Default)]
struct Picture {
    width: usize,
    height: usize,
    /// При отдельной маске цвет и маска идут попарно. Клиент получает ответ после последней пары.
    rgb_rows: usize,
    alpha_rows: usize,
    /// Сколько точек было в файле: ширина и, в старшей половине, высота.
    source: u32,
    clear: bool,
    /// Файл оборван: это не вся картинка.
    torn: bool,
    /// Точки. Пусто, если программа дала место под картинку вместе с вызовом: тогда строки ложатся сразу к ней.
    pixels: Vec<u8>,
}
impl Picture {
    /// Для PICTURE_DATA_ALPHA выдаём полосы прямо в обе части ответа, без промежуточного кадра.
    fn separate(&mut self, bits: u32, client: &Request, part: &Request, data: &[u8], spare: &mut [u8]) -> Result<u32> {
        let [_, row, clear, mask] = part.arg();
        let (row, len) = (row as usize, part.in_size());
        if self.width == 0 || row != self.alpha_rows || len == 0 {
            return Err(Error::BAD_VALUE);
        }
        let first = row * self.width;
        if mask == 0 {
            let stride = self.width * 2;
            let end = row + len / stride;
            if self.rgb_rows != row || len % stride != 0 || end > self.height ||
                bits == 4 && end < self.height && (end * self.width) % 2 != 0 {
                return Err(Error::BAD_VALUE);
            }
            pass(part, data, client, first * 2, spare)?;
            self.rgb_rows = end;
        } else {
            let per_byte = if bits == 4 { 2 } else { 1 };
            if mask != 1 || len != ((self.rgb_rows - row) * self.width).div_ceil(per_byte) {
                return Err(Error::BAD_VALUE);
            }
            pass(part, data, client, 2 * self.width * self.height + first / per_byte, spare)?;
            self.alpha_rows = self.rgb_rows;
        }
        self.clear |= clear != 0;
        Ok(0)
    }
    fn stride(&self) -> usize {
        self.width.div_ceil(2) * 4
    }
    /// Что ответить программе: числа `PICTURE_OPEN`.
    fn told(&self, number: u32) -> [u32; 4] {
        [number, (self.width | self.height << 16) as u32, self.source, u32::from(self.clear) | u32::from(self.torn) << 1]
    }
}
struct Text {
    bytes: Vec<u8>,
    encoding: u32,
    limit: usize,
    more: bool,
}
enum Out {
    Picture(Picture),
    Text(Text),
    Sound(Box<Song>),
    Archive(Box<Pack>),
    Video(Box<video::Film>),
}
/// Один файл, который нужно разобрать.
struct Job {
    id: u32,
    module: String,
    format: String,
    /// Имя формата для человека.
    title: String,
    /// Путь к файлу. Файл не с диска — только его имя или пусто.
    path: String,
    arg: [u32; 4],
    /// Вызов клиента: ответим на него, когда всё будет готово. У песни, которая уже играет, его нет: ответ дан.
    request: Option<Request>,
    client: u32,
    /// Программа, которой это нужно: связей со службой у неё может быть несколько.
    process: u32,
    source: Source,
    size: u64,
    /// Какую часть файла модуль уже взял.
    taken: Taken,
    /// Свои файлы модуля, которые он для этой работы открыл, и сколько взял из них.
    own: Vec<(String, Arc<File<'static>>, Taken)>,
    running: bool,
    started: u64,
    /// Когда модуль последний раз просил байты.
    read: u64,
    out: Out,
}
/// Имя файла без папки.
fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}
impl Job {
    /// Какую долю своих файлов модуль уже взял, в тысячных.
    fn share(&self) -> u32 {
        let whole = self.own.iter().fold(self.size, |sum, (_, file, _)| sum.saturating_add(file.size())).max(1);
        let taken = self.own.iter().fold(self.taken.size(), |sum, (.., taken)| sum.saturating_add(taken.size())).min(whole);
        (taken as f64 / whole as f64 * 1000.0) as u32
    }
    /// Файл взят весь, и вот уже сколько миллисекунд модуль ничего не просит: он считает звук. Ноль — ещё читает. Судить по доле нельзя: в
    /// своём большом файле модуль бывает нужен один кусочек (список длин у SID), и доля тогда до целого не дойдёт никогда.
    fn thinks(&self) -> u32 {
        let whole = self.running && self.size > 0 && self.taken.size() >= self.size;
        if whole { ((os::clock_us() - self.read) / 1000).min(u64::from(u32::MAX)) as u32 } else { 0 }
    }
}
/// Какие части файла модуль уже брал. Складывать взятые байты мало: иной модуль перечитывает одно и то же место, и тогда сумма дорастает до
/// размера файла раньше, чем он прочитан, — полоска «Читаю файл» полна, а чтение идёт (так было 29.12.2026 с песней в четыре мегабайта).
/// Поэтому файл поделён на части, и у каждой — своя отметка: взяли её второй раз — ничего не прибавилось.
struct Taken {
    whole: u64,
    /// Байтов в одной части.
    part: u64,
    /// По разряду на часть.
    marks: Vec<u32>,
    count: u64,
}
impl Taken {
    /// Частей не больше четырёх тысяч, и каждая — не меньше четырёх килобайтов.
    fn new(whole: u64) -> Taken {
        let part = whole.div_ceil(4096).next_power_of_two().max(4096);
        Taken { whole, part, marks: vec![0; whole.div_ceil(part).div_ceil(32) as usize], count: 0 }
    }
    fn mark(&mut self, offset: u64, size: usize) {
        let end = offset.saturating_add(size as u64).min(self.whole);
        for part in offset / self.part..end.div_ceil(self.part) {
            let (word, bit) = (&mut self.marks[(part / 32) as usize], 1 << (part % 32));
            self.count += u64::from(*word & bit == 0);
            *word |= bit;
        }
    }
    fn size(&self) -> u64 {
        (self.count * self.part).min(self.whole)
    }
}
/// Готовое лежит у нас, пока клиент его не заберёт и не закроет.
struct Ready<T> {
    client: u32,
    number: u32,
    what: T,
}

/// Служба под замком: кроме главного потока, её зовут те, что открывают файлы.
type Shared = &'static Mutex<Service>;

struct Service {
    files: &'static Files,
    registry: Registry,
    workers: Vec<Worker>,
    jobs: Vec<Job>,
    /// Последний выданный номер: и работам, и готовому.
    last: u32,
    pictures: Vec<Ready<Picture>>,
    texts: Vec<Ready<Text>>,
    /// Сюда читаем байты файла для модуля.
    scratch: Vec<u8>,
    /// Сколько файлов сейчас открывают.
    opening: u32,
    /// Кто ждёт диска: один — для песен, которые слушают, другой — для архивов, третий — для всего остального. У архивов поток свой, потому что
    /// открываемая картинка может сама лежать в архиве: пока один поток ждёт её байтов, другой читает для неё сам архив.
    songs: &'static Reader,
    packs: &'static Reader,
    others: &'static Reader,
}

/// Текст в поле структуры: с нулём в конце, букву пополам не режем.
fn put(to: &mut [u8], text: &str) {
    let size = text.floor_char_boundary(to.len() - 1);
    to[..size].copy_from_slice(&text.as_bytes()[..size]);
}
/// Забрать данные вызова целиком: начало уже пришло в `data`, остальное дочитываем у клиента.
fn take(request: &Request, data: &[u8], to: &mut [u8]) -> bool {
    let mut done = data.len().min(to.len());
    to[..done].copy_from_slice(&data[..done]);
    while done < to.len() {
        match request.fetch(done, &mut to[done..]) {
            Ok(0) | Err(_) => return false,
            Ok(got) => done += got,
        }
    }
    true
}

/// Путь к файлу из данных вызова. Файлы открываем только тем, у кого есть на это право.
fn file_of<'a>(request: &Request, data: &'a [u8]) -> Result<&'a str> {
    if !request.has_right("files") {
        return Err(Error::DENIED);
    }
    core::str::from_utf8(data).ok().filter(|path| !path.is_empty() && request.in_size() <= path.len()).ok_or(Error::BAD_VALUE)
}

/// Передать данные одного вызова в ответ на другой, с места `at`: так строки картинки от модуля попадают к программе.
fn pass(from: &Request, data: &[u8], to: &Request, at: usize, spare: &mut [u8]) -> Result {
    let size = from.in_size();
    let mut done = 0;
    while done < size {
        let part = if done < data.len() {
            &data[done..size.min(data.len())]
        } else {
            let most = spare.len().min(size - done);
            let got = from.fetch(done, &mut spare[..most])?;
            &spare[..got]
        };
        if part.is_empty() || to.store(at + done, part)? != part.len() {
            return Err(Error::BAD_VALUE);
        }
        done += part.len();
    }
    Ok(())
}

/// Забрать данные вызова в кольцо, начиная с места `from`: место в нём уже есть, но может оказаться двумя частями.
fn pour(request: &Request, ring: &mut VecDeque<u8>, from: usize) -> bool {
    let (mut done, size) = (0, ring.len() - from);
    while done < size {
        let (first, second) = ring.as_mut_slices();
        let to = if from + done < first.len() { &mut first[from + done..] } else { &mut second[from + done - first.len()..] };
        match request.fetch(done, to) {
            Ok(0) | Err(_) => return false,
            Ok(got) => done += got,
        }
    }
    true
}

fn main() -> Result {
    // Открытые файлы живут в работах, а работы — пока идёт разбор: связь с files нужна на всё время службы.
    let files: &'static Files = Box::leak(Box::new(Files::open()?));
    let (formats, picture, text, music) = (Port::serve("formats")?, Port::serve("picture")?, Port::serve("text")?, Port::serve("music")?);
    let archive = Port::serve("archive")?;
    let video = Port::serve("video")?;
    let modules = [Port::serve("codec.picture")?, Port::serve("codec.text")?, Port::serve("codec.sound")?, Port::serve("codec.archive")?, Port::serve("codec.video")?];
    let (songs, packs, others) = (Reader::new(files, os::FOREVER), Reader::new(files, READER_STAYS), Reader::new(files, os::FOREVER));
    let service: Shared = Box::leak(Box::new(Mutex::new(Service {
        files,
        registry: Registry::default(),
        workers: Vec::new(),
        jobs: Vec::new(),
        last: 0,
        pictures: Vec::new(),
        texts: Vec::new(),
        scratch: vec![0; 65536],
        opening: 0,
        songs,
        packs,
        others,
    })));
    songs.start(service)?;
    packs.start(service)?;
    others.start(service)?;
    let mut buffer = vec![0; 4096];
    loop {
        // Пока идёт работа или жив хоть один модуль, раз в секунду смотрим на часы: не пора ли кого-то снять.
        let wait = if service.lock().rests() { os::FOREVER } else { Duration::from_secs(1) };
        let got = os::receive_any(&mut buffer, wait);
        let mut it = service.lock();
        match got {
            Ok((from, Message::Request(request, data))) => {
                if modules.iter().any(|door| door.id() == from) {
                    it.module_calls(request, data);
                } else if from == picture.id() {
                    it.picture(request, data);
                } else if from == text.id() {
                    it.text(request, data);
                } else if from == music.id() {
                    it.music(request, data);
                } else if from == archive.id() {
                    it.archive(request, data);
                } else if from == video.id() {
                    it.video(request, data);
                } else if from == formats.id() {
                    it.formats(request, data);
                }
            }
            Ok((from, Message::Gone(client))) if modules.iter().any(|door| door.id() == from) => it.module_gone(client),
            Ok((_, Message::Gone(client))) => it.client_gone(client),
            Ok((_, Message::Event(_))) | Err(Error::TIMEOUT) => {}
            Err(why) => return Err(why),
        }
        it.tick();
    }
}

impl Service {
    /// Ничего не идёт и ничего не намечается.
    fn rests(&self) -> bool {
        self.workers.is_empty() && self.jobs.is_empty() && self.opening == 0
    }
    fn number(&mut self) -> u32 {
        self.last = self.last.wrapping_add(1).max(1);
        self.last
    }
    /// Что это за файл. Не нашли — может быть, модуль положили только что: смотрим диски ещё раз.
    /// Отказ — `usual`, а если на дисках нет ни одной папки `SYSTEM31/FORMATS`, то `ABSENT`: тогда дело не в файле, а в том, что
    /// модулей форматов нет вовсе. По этому отказу оболочка предлагает человеку создать папку.
    fn look(&mut self, name: &str, head: &[u8], kind: Option<u32>, usual: Error) -> Result<usize> {
        let mut found = self.registry.find(name, head, kind);
        if found.is_none() && self.registry.refresh(self.files, true) {
            found = self.registry.find(name, head, kind);
        }
        found.ok_or(if self.registry.folders == 0 { Error::ABSENT } else { usual })
    }

    // ---- Программы ----

    /// Интерфейс formats: что за файл и какие форматы есть.
    fn formats(&mut self, request: Request, data: &[u8]) {
        self.registry.refresh(self.files, false);
        let found = match request.code() {
            FORMATS_LIST => Some(request.arg()[0] as usize).filter(|number| *number < self.registry.formats.len()).ok_or(Error::NOT_FOUND),
            FORMATS_OF_FILE => match file_of(&request, data) {
                Ok(path) => {
                    self.opening += 1;
                    return self.others.open(request, path, None);
                }
                Err(why) => Err(why),
            },
            FORMATS_OF_DATA => {
                let end = data.iter().position(|byte| *byte == 0).unwrap_or(data.len());
                let head = data.get(end + 1..).unwrap_or(&[]);
                let name = core::str::from_utf8(&data[..end]).unwrap_or("");
                self.look(name, &head[..head.len().min(FORMATS_HEAD as usize)], None, Error::NOT_FOUND)
            }
            _ => Err(Error::NO_OPERATION),
        };
        self.tell(request, found);
    }
    /// Рассказать программе о формате с этим номером.
    fn tell(&self, request: Request, found: Result<usize>) {
        let _ = match found {
            Ok(number) => request.reply(0, [0; 4], os::bytes_of(&[self.registry.formats[number].about(number)])),
            Err(why) => request.refuse(why),
        };
    }
    /// Файл открылся, а может, и нет: узнаём его формат и берёмся за дело. Зовёт это поток из `reader.rs`.
    fn opened(&mut self, request: Request, path: &str, kind: Option<u32>, opened: Opened) {
        self.opening -= 1;
        let name = name_of(path);
        match (opened, kind) {
            (Err(Error::NOT_FOUND), Some(FORMATS_VIDEO)) => drop(request.refuse(Error::NO_MEDIA)),
            (Err(why), _) => drop(request.refuse(why)),
            (Ok((_, head)), None) => {
                let found = self.look(name, &head, None, Error::NOT_FOUND);
                self.tell(request, found);
            }
            (Ok((file, head)), Some(kind)) => {
                let prepare = || {
                    // Формата не нашлось — для программы это «не картинка» или «не текст».
                    let format = self.look(name, &head, Some(kind), Error::BAD_VALUE)?;
                    let (arg, size) = (self.wish(kind, &request)?, file.size());
                    Ok((Source::File(Arc::new(file)), size, String::from(path), format, arg))
                };
                let prepared = prepare();
                self.begin(kind, request, prepared);
            }
        }
    }

    /// Сколько файла уже прочитано: ответ на `MUSIC_SHARE` и `PICTURE_SHARE`. Спрашивают обычно по другой связи: та, что открывает файл, ещё
    /// ждёт ответа. Поэтому работу находим по программе и по имени: работа помнит имя файла без папки. `mine` — такая ли это работа.
    fn share(&self, request: Request, data: &[u8], mine: impl Fn(&Job) -> bool) {
        let process = request.process();
        let name = core::str::from_utf8(data).ok().filter(|name| request.in_size() <= name.len()).map_or("", name_of);
        let job = self.jobs.iter().rev().find(|job| job.process == process && name_of(&job.path) == name && mine(job));
        let _ = match job {
            Some(job) if !name.is_empty() => request.reply(0, [job.share(), job.thinks(), 0, 0], &[]),
            _ => request.refuse(Error::NOT_FOUND),
        };
    }

    /// Интерфейс picture.
    fn picture(&mut self, request: Request, data: &[u8]) {
        let [number, first, ..] = request.arg();
        let mine = self.pictures.iter().position(|ready| ready.client == request.client() && ready.number == number);
        let _ = match (request.code(), mine) {
            (PICTURE_OPEN | PICTURE_DATA | PICTURE_DATA_ALPHA, _) => return self.open(FORMATS_PICTURE, request, data),
            (PICTURE_SHARE, _) => return self.share(request, data, |job| matches!(job.out, Out::Picture(_))),
            (PICTURE_READ, Some(at)) if (first as usize) < self.pictures[at].what.height => {
                let picture = &self.pictures[at].what;
                let line = picture.stride();
                let rows = (request.out_size() / line).min(picture.height - first as usize);
                request.reply(0, [rows as u32, 0, 0, 0], &picture.pixels[first as usize * line..][..rows * line])
            }
            (PICTURE_CLOSE, Some(at)) => {
                self.pictures.remove(at);
                request.reply(0, [0; 4], &[])
            }
            (PICTURE_READ | PICTURE_CLOSE, _) => request.refuse(Error::BAD_VALUE),
            _ => request.refuse(Error::NO_OPERATION),
        };
    }
    /// Интерфейс text.
    fn text(&mut self, request: Request, data: &[u8]) {
        let [number, from, ..] = request.arg();
        let mine = self.texts.iter().position(|ready| ready.client == request.client() && ready.number == number);
        let _ = match (request.code(), mine) {
            (TEXT_OPEN, _) => return self.open(FORMATS_TEXT, request, data),
            (TEXT_READ, Some(at)) => {
                let bytes = &self.texts[at].what.bytes;
                let part = &bytes[(from as usize).min(bytes.len())..];
                let part = &part[..part.len().min(request.out_size())];
                request.reply(0, [part.len() as u32, 0, 0, 0], part)
            }
            (TEXT_CLOSE, Some(at)) => {
                self.texts.remove(at);
                request.reply(0, [0; 4], &[])
            }
            (TEXT_READ | TEXT_CLOSE, _) => request.refuse(Error::BAD_VALUE),
            _ => request.refuse(Error::NO_OPERATION),
        };
    }
    /// Интерфейс music.
    fn music(&mut self, request: Request, data: &[u8]) {
        let ([number, a, ..], client) = (request.arg(), request.client());
        if matches!(request.code(), MUSIC_OPEN | MUSIC_DATA) {
            return self.open(FORMATS_SOUND, request, data);
        }
        if request.code() == MUSIC_LIVE {
            return self.live(request, data);
        }
        if request.code() == MUSIC_BRING {
            return self.bring(request, data);
        }
        if request.code() == MUSIC_SHARE {
            // Просьбы «только узнать» не в счёт: их программа шлёт о той же песне сама, и ждут не их.
            return self.share(request, data, |job| matches!(job.out, Out::Sound(_)) && job.arg[0] != MUSIC_ABOUT);
        }
        // Песня — это работа, на открытие которой мы уже ответили.
        let found = self.jobs.iter().position(|job| job.id == number && job.client == client && job.request.is_none());
        let Some((at, Out::Sound(song))) = found.map(|at| (at, &mut self.jobs[at].out)) else {
            let known = (MUSIC_READ..=MUSIC_KNOW).contains(&request.code()) || request.code() == MUSIC_EVEN;
            let _ = request.refuse(if known { Error::BAD_VALUE } else { Error::NO_OPERATION });
            return;
        };
        match request.code() {
            MUSIC_READ => song.read(request),
            MUSIC_KNOW => song.know(request),
            MUSIC_FEED => match &mut self.jobs[at].source {
                Source::Live(live) => live.feed(request),
                Source::Gather(_) => self.gather(at, request, data),
                _ => drop(request.refuse(Error::BAD_VALUE)),
            },
            MUSIC_SEEK if u32::from(song.about.flags) & MUSIC_CAN_SEEK != 0 => song.order(request, CODEC_SEEK, a),
            MUSIC_EVEN if u32::from(song.about.flags) & MUSIC_CAN_LEVEL != 0 => {
                song.plain = request.arg()[2] == 0;
                song.order(request, CODEC_SEEK, a);
            }
            MUSIC_SONG if a < u32::from(song.about.songs) => song.order(request, CODEC_SONG, a),
            MUSIC_LEVELS => song.levels(request),
            MUSIC_PICTURE => {
                let part = &song.picture[(a as usize).min(song.picture.len())..];
                let part = &part[..part.len().min(request.out_size())];
                let _ = request.reply(0, [part.len() as u32, 0, 0, 0], part);
            }
            MUSIC_CLOSE => {
                song.close();
                let mut job = self.jobs.remove(at);
                if let Source::Live(live) = &mut job.source {
                    live.close();
                }
                let _ = request.reply(0, [0; 4], &[]);
            }
            MUSIC_SEEK | MUSIC_SONG | MUSIC_EVEN => drop(request.refuse(Error::BAD_VALUE)),
            _ => drop(request.refuse(Error::NO_OPERATION)),
        }
    }
    /// Интерфейс archive.
    fn archive(&mut self, request: Request, data: &[u8]) {
        let (number, client) = (request.arg()[0], request.client());
        if request.code() == ARCHIVE_OPEN {
            return self.open(FORMATS_ARCHIVE, request, data);
        }
        let found = self.jobs.iter().position(|job| job.id == number && job.client == client && job.request.is_none());
        let Some((at, Out::Archive(pack))) = found.map(|at| (at, &mut self.jobs[at].out)) else {
            let known = (ARCHIVE_LIST..=ARCHIVE_CLOSE).contains(&request.code());
            let _ = request.refuse(if known { Error::BAD_VALUE } else { Error::NO_OPERATION });
            return;
        };
        match request.code() {
            ARCHIVE_LIST => pack.list(request),
            ARCHIVE_READ => pack.read(request),
            ARCHIVE_CLOSE => {
                pack.close();
                self.jobs.remove(at); // а с работой закрывается и файл архива: после ответа его уже можно стереть
                let _ = request.reply(0, [0; 4], &[]);
            }
            _ => drop(request.refuse(Error::NO_OPERATION)),
        }
    }
    fn video(&mut self, request: Request, data: &[u8]) {
        if matches!(request.code(), VIDEO_OPEN | VIDEO_STREAM) {
            return self.open(FORMATS_VIDEO, request, data);
        }
        let found = self.jobs.iter().position(|job| job.id == request.arg()[0] && job.client == request.client() && job.request.is_none());
        let Some((at, Out::Video(film))) = found.map(|at| (at, &mut self.jobs[at].out)) else {
            let _ = request.refuse(Error::BAD_VALUE);
            return;
        };
        match request.code() {
            VIDEO_READ => film.read(request),
            VIDEO_FEED => match &mut self.jobs[at].source {
                Source::Live(live) => live.feed(request),
                _ => drop(request.refuse(Error::BAD_VALUE)),
            },
            VIDEO_CLOSE => {
                film.over(Error::STOPPED);
                if let Source::Live(mut live) = self.jobs.remove(at).source {
                    live.close();
                }
                let _ = request.reply(0, [0; 4], &[]);
            }
            _ => drop(request.refuse(Error::NO_OPERATION)),
        }
    }
    /// Есть ли место ещё для одной песни.
    fn free(&self) -> Result {
        let songs = self.jobs.iter().filter(|job| matches!(job.out, Out::Sound(_))).count();
        if songs < MUSIC_LIMIT as usize { Ok(()) } else { Err(Error::FULL) }
    }
    /// Что просят получить: числа для модуля (`abi/codec.h`). Заодно — есть ли куда положить готовое.
    fn wish(&self, kind: u32, request: &Request) -> Result<[u32; 4]> {
        let [a, b, c, d] = request.arg();
        if kind == FORMATS_SOUND {
            self.free()?;
            return match a {
                MUSIC_PCM | MUSIC_CHIPS | MUSIC_ABOUT if b <= 192_000 => Ok([a, b, c, d]),
                _ => Err(Error::BAD_VALUE),
            };
        }
        if kind == FORMATS_VIDEO {
            let open = self.jobs.iter().filter(|job| matches!(job.out, Out::Video(_))).count();
            return if open < VIDEO_LIMIT as usize { Ok([0; 4]) } else { Err(Error::FULL) };
        }
        if kind == FORMATS_ARCHIVE {
            let open = self.jobs.iter().filter(|job| matches!(job.out, Out::Archive(_))).count();
            return if open < ARCHIVE_LIMIT as usize { Ok([0; 4]) } else { Err(Error::FULL) };
        }
        if kind == FORMATS_PICTURE {
            let (width, height) = (a & 0xFFFF, a >> 16);
            if b > PICTURE_COVER || (width == 0) != (height == 0) || width > 4096 || height > 4096 {
                return Err(Error::BAD_VALUE);
            }
            if request.code() == PICTURE_DATA_ALPHA {
                if width == 0 || b != PICTURE_COVER || c != 0 || !matches!(d, 4 | 8) {
                    return Err(Error::BAD_VALUE);
                }
                let count = (width * height) as usize;
                let size = count * 2 + if d == 4 { count.div_ceil(2) } else { count };
                if request.out_size() < size {
                    return Err(Error::TOO_BIG);
                }
                return Ok([a, b, 0, d]);
            }
            if request.out_size() == 0 && self.pictures.len() >= PICTURE_LIMIT as usize {
                return Err(Error::FULL);
            }
            return Ok([a, b, c & 0xFF_FFFF, 0]);
        }
        if a > TEXT_KOI8R {
            return Err(Error::BAD_VALUE);
        }
        if self.texts.len() >= TEXT_SHELF as usize {
            return Err(Error::FULL);
        }
        Ok([a, if b == 0 || b > TEXT_LIMIT { TEXT_LIMIT } else { b }, 0, 0])
    }
    /// Программа просит картинку или текст: находим формат и ставим работу в очередь. Ответ программе — когда модуль закончит.
    fn open(&mut self, kind: u32, request: Request, data: &[u8]) {
        self.registry.refresh(self.files, false);
        let picture_data = kind == FORMATS_PICTURE && matches!(request.code(), PICTURE_DATA | PICTURE_DATA_ALPHA);
        let stream = kind == FORMATS_VIDEO && request.code() == VIDEO_STREAM;
        if !(stream || picture_data || request.code() == MUSIC_DATA && kind == FORMATS_SOUND) {
            // Файл с диска: откроет его другой поток, а продолжим мы в `opened`.
            match self.wish(kind, &request).and_then(|_| file_of(&request, data)) {
                Ok(path) => {
                    self.opening += 1;
                    let reader = match kind {
                        FORMATS_SOUND if request.arg()[0] != MUSIC_ABOUT => self.songs,
                        FORMATS_VIDEO => self.songs,
                        FORMATS_ARCHIVE => self.packs,
                        _ => self.others,
                    };
                    reader.open(request, path, Some(kind));
                }
                Err(why) => drop(request.refuse(why)),
            }
            return;
        }
        let prepared = (|| {
            let arg = self.wish(kind, &request)?;
            if stream {
                if data.len() != VIDEO_HEADER as usize || request.in_size() != data.len() {
                    return Err(Error::BAD_VALUE);
                }
                let format = self.look("", data, Some(kind), Error::BAD_VALUE)?;
                if !self.registry.formats[format].live {
                    return Err(Error::NO_OPERATION);
                }
                return Ok((Source::Live(Live::with_header(data)), u64::MAX, String::new(), format, arg));
            }
            if picture_data {
                // Файл — в памяти клиента: его начало уже пришло вместе с вызовом, по нему и узнаём формат.
                let format = self.look("", &data[..data.len().min(FORMATS_HEAD as usize)], Some(kind), Error::BAD_VALUE)?;
                return Ok((Source::Data, request.in_size() as u64, String::new(), format, arg));
            }
            let format = self.look("", &data[..data.len().min(FORMATS_HEAD as usize)], Some(kind), Error::BAD_VALUE)?;
            let mut whole = Vec::new();
            if request.in_size() > DATA_MOST || whole.try_reserve_exact(request.in_size()).is_err() {
                return Err(Error::TOO_BIG);
            }
            whole.resize(request.in_size(), 0);
            if take(&request, data, &mut whole) {
                Ok((Source::Memory(whole), request.in_size() as u64, String::new(), format, arg))
            } else {
                Err(Error::BAD_VALUE)
            }
        })();
        self.begin(kind, request, prepared);
    }
    /// Откуда брать байты, известно, формат узнан: ставим работу в очередь.
    fn begin(&mut self, kind: u32, request: Request, prepared: Result<(Source, u64, String, usize, [u32; 4])>) {
        let (source, size, path, format, arg) = match prepared {
            Ok(prepared) => prepared,
            Err(why) => {
                let _ = request.refuse(why);
                return;
            }
        };
        let format = &self.registry.formats[format];
        let (module, format, title) = (format.module.clone(), format.id.clone(), format.name.clone());
        let out = match kind {
            FORMATS_PICTURE => Out::Picture(Picture::default()),
            FORMATS_SOUND => Out::Sound(Box::new(Song::new(arg[0]))),
            FORMATS_ARCHIVE => Out::Archive(Box::default()),
            FORMATS_VIDEO => Out::Video(Box::default()),
            _ => Out::Text(Text { bytes: Vec::new(), encoding: arg[0], limit: arg[1] as usize, more: false }),
        };
        let (id, client, process) = (self.number(), request.client(), request.process());
        self.jobs.push(Job {
            id,
            module,
            format,
            title,
            path,
            arg,
            request: Some(request),
            client,
            process,
            source,
            size,
            taken: Taken::new(size),
            own: Vec::new(),
            running: false,
            started: os::clock_us(),
            read: 0,
            out,
        });
        self.serve();
    }
    /// Программа ушла: её готовое и её работы больше не нужны. Модуль, занятый такой работой, узнает об этом при следующем вызове.
    fn client_gone(&mut self, client: u32) {
        self.pictures.retain(|ready| ready.client != client);
        self.texts.retain(|ready| ready.client != client);
        for job in self.jobs.extract_if(.., |job| job.client == client) {
            match job.out {
                Out::Sound(mut song) => song.close(),
                Out::Archive(mut pack) => pack.close(),
                Out::Video(mut film) => film.over(Error::STOPPED),
                _ => {}
            }
            if let Source::Live(mut live) = job.source {
                live.close();
            }
        }
    }
    /// Программа приносит прямой эфир. Ответ — сразу: чтобы модуль понял, что это за звук, ему нужны следующие байты, а отдать их программа
    /// сможет, только зная номер.
    fn live(&mut self, request: Request, data: &[u8]) {
        self.registry.refresh(self.files, false);
        let prepared = (|| {
            let arg = self.wish(FORMATS_SOUND, &request)?;
            let mime = core::str::from_utf8(data).ok().filter(|_| arg[0] == MUSIC_PCM).ok_or(Error::BAD_VALUE)?;
            let mut found = self.registry.live(mime);
            if found.is_none() && self.registry.refresh(self.files, true) {
                found = self.registry.live(mime);
            }
            let format = found.ok_or(if self.registry.folders == 0 { Error::ABSENT } else { Error::BAD_VALUE })?;
            Ok((format, [arg[0], arg[1], 0, MUSIC_MAIN]))
        })();
        let (format, arg) = match prepared {
            Ok(prepared) => prepared,
            Err(why) => {
                let _ = request.refuse(why);
                return;
            }
        };
        let format = &self.registry.formats[format];
        let (module, format, title) = (format.module.clone(), format.id.clone(), format.name.clone());
        let (id, client, process, now) = (self.number(), request.client(), request.process(), os::clock_us());
        if request.reply(0, [id, 0, 0, 0], &[]).is_ok() {
            let (source, out) = (Source::Live(Live::default()), Out::Sound(Box::new(Song::new(arg[0]))));
            self.jobs.push(Job {
                id,
                module,
                format,
                title,
                path: String::new(),
                arg,
                request: None,
                client,
                process,
                source,
                size: u64::MAX,
                taken: Taken::new(0),
                own: Vec::new(),
                running: false,
                started: now,
                read: now,
                out,
            });
            self.serve();
        }
    }
    /// Программа принесёт файл сама, кусок за куском: это песня из сети. Узнавать её пока не по чему — заводим работу без модуля и отвечаем
    /// номером. Место под файл берём сразу всё: лучше отказаться сейчас, чем на последнем куске.
    fn bring(&mut self, request: Request, data: &[u8]) {
        let prepared = (|| {
            let size = request.arg()[1] as usize;
            let name = core::str::from_utf8(data).ok().filter(|name| request.in_size() <= name.len()).ok_or(Error::BAD_VALUE)?;
            self.free()?;
            let [mode, _, cards, song] = request.arg();
            if !matches!(mode, MUSIC_PCM | MUSIC_CHIPS) {
                return Err(Error::BAD_VALUE);
            }
            if size > DATA_MOST {
                return Err(Error::TOO_BIG);
            }
            os::fits(size)?;
            let mut whole = Vec::new();
            whole.try_reserve_exact(size).map_err(|_| Error::NO_MEMORY)?;
            Ok((name_of(name).into(), whole, [mode, 0, cards, song]))
        })();
        let (path, whole, arg) = match prepared {
            Ok(prepared) => prepared,
            Err(why) => {
                let _ = request.refuse(why);
                return;
            }
        };
        let (id, client, process) = (self.number(), request.client(), request.process());
        if request.reply(0, [id, 0, 0, 0], &[]).is_ok() {
            self.jobs.push(Job {
                id,
                module: String::new(),
                format: String::new(),
                title: String::new(),
                path,
                arg,
                request: None,
                client,
                process,
                source: Source::Gather(whole),
                size: 0,
                taken: Taken::new(0),
                own: Vec::new(),
                running: false,
                started: os::clock_us(),
                read: 0,
                out: Out::Sound(Box::new(Song::new(arg[0]))),
            });
        }
    }
    /// Следующий кусок такого файла; пустой — файл здесь весь.
    fn gather(&mut self, at: usize, request: Request, data: &[u8]) {
        let Source::Gather(whole) = &mut self.jobs[at].source else { return };
        let (from, size) = (whole.len(), request.in_size());
        let done = match size {
            0 => self.gathered(at),
            _ if size > MUSIC_FEED_LIMIT as usize => Err(Error::BAD_VALUE),
            _ if from + size > DATA_MOST => Err(Error::TOO_BIG),
            // Размер назвали заранее — место уже есть. Не назвали — берём по мере нужды, оставляя немного остальным.
            _ if whole.capacity() < from + size && (whole.try_reserve(size).is_err() || os::spare(size).is_err()) => Err(Error::NO_MEMORY),
            _ => {
                whole.resize(from + size, 0);
                let taken = take(&request, data, &mut whole[from..]);
                if !taken {
                    whole.truncate(from);
                }
                taken.then_some(()).ok_or(Error::BAD_VALUE)
            }
        };
        let _ = match done {
            Ok(()) => request.reply(0, [0; 4], &[]),
            Err(why) => request.refuse(why),
        };
        self.serve();
    }
    /// Файл принесли весь: узнаём, что это, и ставим в очередь к модулю — дальше с ним всё, как с любым другим.
    fn gathered(&mut self, at: usize) -> Result {
        let Source::Gather(whole) = &mut self.jobs[at].source else { return Err(Error::BAD_VALUE) };
        let (whole, name) = (core::mem::take(whole), self.jobs[at].path.clone());
        self.registry.refresh(self.files, false);
        let format = match self.look(&name, &whole[..whole.len().min(FORMATS_HEAD as usize)], Some(FORMATS_SOUND), Error::BAD_VALUE) {
            Ok(format) => &self.registry.formats[format],
            Err(why) => {
                if let Out::Sound(song) = &mut self.jobs[at].out {
                    song.over(why);
                }
                return Err(why);
            }
        };
        let job = &mut self.jobs[at];
        (job.module, job.format, job.title) = (format.module.clone(), format.id.clone(), format.name.clone());
        (job.size, job.taken, job.started) = (whole.len() as u64, Taken::new(whole.len() as u64), os::clock_us());
        job.source = Source::Memory(whole);
        Ok(())
    }
    /// Модуль играет песню или держит открытый архив: пока это не кончится, другой работы он не возьмёт.
    fn plays(&self, worker: &Worker) -> bool {
        worker.job.is_some_and(|id| self.jobs.iter().any(|job| job.id == id && job.request.is_none()))
    }

    // ---- Модули форматов ----

    /// Раздать работу: модулю, который её ждёт, — первую из очереди для него. Для работы, у которой модуля нет, — запустить его.
    fn serve(&mut self) {
        let now = os::clock_us();
        for worker in &mut self.workers {
            let Some(job) = self.jobs.iter_mut().find(|job| !job.running && job.module == worker.module) else { continue };
            let Some(request) = worker.waiting.take() else { continue };
            let mut told = codec_job { id: job.id, size_low: job.size as u32, size_high: (job.size >> 32) as u32, arg: job.arg, ..Default::default() };
            put(&mut told.format, &job.format);
            put(&mut told.name, name_of(&job.path));
            // Ответ не ушёл — модуля уже нет: об этом скажет ядро, и работу возьмёт следующий его запуск.
            if request.reply(0, [0; 4], os::bytes_of(&[told])).is_ok() {
                (job.running, job.started, worker.job, worker.since) = (true, now, Some(job.id), now);
            }
        }
        let waiting: Vec<String> =
            self.jobs.iter().filter(|job| !job.running && !matches!(job.source, Source::Gather(_))).map(|job| job.module.clone()).collect();
        for module in waiting {
            // Такой модуль уже есть и скоро освободится — подождём его. Занят песней — нужен второй такой же.
            let twins: Vec<bool> = self.workers.iter().filter(|worker| worker.module == module).map(|worker| self.plays(worker)).collect();
            if twins.contains(&false) || twins.len() >= TWINS {
                continue;
            }
            if let Err(why) = self.start(&module) {
                self.fail_module(&module, why);
            }
        }
    }
    /// Запустить модуль формата. Прав ему не даём никаких — что бы он ни написал в своём описании: права программы действуют,
    /// только если их дал запустивший. И другие службы ему закрыты вовсе: модуль лежит на любой карте, о нём человека не спрашивали, поэтому ни окна, ни
    /// мыши, ни настроек у него быть не может.
    fn start(&mut self, module: &str) -> Result {
        let path = format!("{module}/program.elf");
        if self.files.info(&path)?.size > u64::from(PROGRAMS_FILE_LIMIT) {
            return Err(Error::TOO_BIG);
        }
        let image = self.files.read(&path)?;
        // Звук слышно сразу: опоздал модуль — песня прервалась. Картинка подождёт.
        let urgent = self.registry.formats.iter().any(|format| format.module == module && matches!(format.kind, FORMATS_SOUND | FORMATS_VIDEO));
        let (handle, process) = Process::launch(&image, &Launch { urgent, alone: true, ..Launch::default() }).map_err(|(why, word)| {
            os::warn!("format module {module} was not started: {why} {word}");
            why
        })?;
        self.workers.push(Worker { module: module.into(), process, handle, client: 0, waiting: None, since: os::clock_us(), job: None, alone: 0 });
        Ok(())
    }
    /// Модуль не запускается: всем, кто ждёт его в очереди, отказать.
    fn fail_module(&mut self, module: &str, why: Error) {
        let waiting: Vec<u32> = self.jobs.iter().filter(|job| !job.running && job.module == module).map(|job| job.id).collect();
        waiting.into_iter().for_each(|id| self.finish(id, Err(why)));
    }
    /// Работа кончилась: ответить программе. Готовое остаётся у нас, пока она его не заберёт.
    fn finish(&mut self, id: u32, how: Result) {
        let Some(at) = self.jobs.iter().position(|job| job.id == id) else { return };
        let job = &mut self.jobs[at];
        if let (None, Out::Sound(song)) = (&job.request, &mut job.out) {
            // Песня играла, и модуль закончился. Что успел, программа дослушает, а потом услышит почему; закроет песню она сама.
            return song.over(how.err().unwrap_or(Error::STOPPED));
        }
        if let (None, Out::Archive(pack)) = (&job.request, &mut job.out) {
            return pack.over(how.err().unwrap_or(Error::STOPPED)); // закроет архив сама программа
        }
        if let (None, Out::Video(film)) = (&job.request, &mut job.out) {
            if let Source::Live(live) = &mut job.source {
                live.close();
            }
            return film.over(how.err().unwrap_or(Error::STOPPED));
        }
        let job = self.jobs.remove(at);
        let Some(request) = job.request else { return };
        let _ = match (how, job.out) {
            (Err(why), _) => request.refuse(why),
            // Модуль сказал «готово», а о песне или об архиве не рассказал.
            (Ok(()), Out::Sound(_) | Out::Archive(_) | Out::Video(_)) => request.refuse(Error::BAD_VALUE),
            // «Готово» без картинки — такого не бывает: модуль ошибся.
            (Ok(()), Out::Picture(picture)) if picture.width == 0 => request.refuse(Error::BAD_VALUE),
            (Ok(()), Out::Picture(picture)) if job.arg[3] != 0 && picture.alpha_rows != picture.height => request.refuse(Error::BAD_VALUE),
            // Строки уже у программы: осталось сказать, что вышло.
            (Ok(()), Out::Picture(picture)) if picture.pixels.is_empty() => request.reply(0, picture.told(0), &[]),
            (Ok(()), Out::Picture(_)) if self.pictures.len() >= PICTURE_LIMIT as usize => request.refuse(Error::FULL),
            (Ok(()), Out::Text(_)) if self.texts.len() >= TEXT_SHELF as usize => request.refuse(Error::FULL),
            (Ok(()), Out::Picture(picture)) => {
                let number = self.number();
                let told = picture.told(number);
                self.pictures.push(Ready { client: job.client, number, what: picture });
                request.reply(0, told, &[])
            }
            (Ok(()), Out::Text(text)) => {
                let number = self.number();
                let told = [number, text.bytes.len() as u32, text.encoding, u32::from(text.more)];
                self.texts.push(Ready { client: job.client, number, what: text });
                request.reply(0, told, &[])
            }
        };
    }
    /// Вызов от модуля формата (`abi/codec.h`).
    fn module_calls(&mut self, request: Request, data: &[u8]) {
        // Слушаем только те процессы, которые запустили сами: назваться модулем формата и получить чужие файлы не может никто.
        let Some(at) = self.workers.iter().position(|worker| worker.process == request.process()) else {
            let _ = request.refuse(Error::DENIED);
            return;
        };
        (self.workers[at].client, self.workers[at].since) = (request.client(), os::clock_us());
        let [id, a, b, c] = request.arg();
        if request.code() == CODEC_NEXT {
            // Просит новую работу, не сказав, чем кончилась прежняя, — значит, бросил её.
            if let Some(old) = self.workers[at].job.take() {
                self.finish(old, Err(Error::BAD_VALUE));
            }
            self.workers[at].waiting = Some(request);
            return self.serve();
        }
        if request.code() == CODEC_DONE {
            if self.workers[at].job == Some(id) {
                self.workers[at].job = None;
                if let Some(Out::Picture(picture)) = self.jobs.iter_mut().find(|job| job.id == id).map(|job| &mut job.out) {
                    picture.torn = b & 1 != 0;
                }
                self.finish(id, if a == 0 { Ok(()) } else { Err(Error::of(a as i32)) });
            }
            let _ = request.reply(0, [0; 4], &[]);
            return;
        }
        // Остальное — о работе, которую этот модуль делает сейчас. Её уже нет (программа ушла) — «больше не нужно».
        let job = self.workers[at].job.filter(|now| *now == id).and_then(|id| self.jobs.iter_mut().find(|job| job.id == id));
        let Some(job) = job else {
            let _ = request.refuse(Error::STOPPED);
            return;
        };
        if let (CODEC_READ, 0, Source::Live(live)) = (request.code(), c, &mut job.source) {
            return live.read(request, u64::from(b) << 32 | u64::from(a));
        }
        let done = match (request.code(), &mut job.out) {
            (CODEC_READ, _) => {
                let size = request.out_size().min(self.scratch.len());
                let offset = u64::from(b) << 32 | u64::from(a);
                job.read = os::clock_us();
                match c {
                    0 => job.taken.mark(offset, size),
                    _ => job.own.get_mut(c as usize - 1).into_iter().for_each(|(.., taken)| taken.mark(offset, size)),
                }
                let file = match &job.source {
                    _ if c != 0 => job.own.get(c as usize - 1).map(|(_, file, _)| file),
                    Source::File(file) => Some(file),
                    _ => None,
                };
                if let Some(file) = file {
                    let reader = match job.out {
                        Out::Sound(_) if job.arg[0] != MUSIC_ABOUT => self.songs,
                        Out::Video(_) => self.songs,
                        Out::Archive(_) => self.packs,
                        _ => self.others,
                    };
                    // До ответа HEAD разбираются заголовок и индекс. С этого
                    // момента можно читать основной поток на опережение.
                    let playing = c == 0 && match &job.out {
                        Out::Sound(song) => job.arg[0] != MUSIC_ABOUT && song.about.rate != 0,
                        Out::Video(film) => film.about.frames != 0,
                        _ => false,
                    };
                    return reader.read(request, file, offset, playing, &mut self.scratch);
                }
                let got = match &job.source {
                    _ if c != 0 => Err(Error::BAD_VALUE),
                    Source::Data if offset >= job.size => Ok(0),
                    Source::Data => job.request.as_ref().map_or(Ok(0), |request| request.fetch(offset as usize, &mut self.scratch[..size])),
                    Source::Memory(whole) => {
                        let part = &whole[(offset as usize).min(whole.len())..];
                        let got = part.len().min(size);
                        self.scratch[..got].copy_from_slice(&part[..got]);
                        Ok(got)
                    }
                    Source::File(_) | Source::Live(_) | Source::Gather(_) => Err(Error::BAD_VALUE), // их читают выше, а последнего модуль не видит
                };
                match got {
                    Ok(got) => {
                        let _ = request.reply(0, [got as u32, 0, 0, 0], &self.scratch[..got]);
                        return;
                    }
                    Err(why) => Err(why),
                }
            }
            (CODEC_FILE, _) => {
                let name = core::str::from_utf8(data).ok().filter(|name| request.in_size() <= name.len()).ok_or(Error::BAD_VALUE);
                let mut find = |name: &str| {
                    if let Some(number) = job.own.iter().position(|(own, ..)| own == name) {
                        return Ok(number);
                    }
                    let path = self.registry.own_file(self.files, &job.module, &job.format, &job.path, name)?;
                    let file = self.files.file(&path, FILES_FOR_READ)?;
                    if job.own.len() >= CODEC_FILES as usize {
                        return Err(Error::FULL);
                    }
                    let taken = Taken::new(file.size());
                    job.own.push((name.into(), Arc::new(file), taken));
                    Ok(job.own.len() - 1)
                };
                match name.and_then(&mut find) {
                    Ok(number) => {
                        let size = job.own[number].1.size();
                        let _ = request.reply(0, [number as u32 + 1, size as u32, (size >> 32) as u32, 0], &[]);
                        return;
                    }
                    Err(why) => Err(why),
                }
            }
            (CODEC_PICTURE_HEAD, Out::Picture(picture)) => {
                let (width, height) = ((a & 0xFFFF) as usize, (a >> 16) as usize);
                let size = width.div_ceil(2) * 4 * height;
                let (theirs, mut pixels) = (job.request.as_ref().map_or(0, Request::out_size), Vec::new());
                let most = if theirs == 0 { PICTURE_MOST } else { theirs };
                if job.arg[3] != 0 && c >> 8 != job.arg[3] {
                    // Дисковый модуль старой версии выдаёт только обычный RGB565.
                    Err(Error::NO_OPERATION)
                } else if job.arg[3] != 0 && a != job.arg[0] {
                    Err(Error::BAD_VALUE)
                } else if width == 0 || height == 0 || job.arg[3] == 0 && (size > most || theirs == 0 && pixels.try_reserve_exact(size).is_err()) {
                    Err(Error::TOO_BIG)
                } else {
                    if theirs == 0 {
                        pixels.resize(size, 0);
                    }
                    *picture = Picture { width, height, source: b, clear: c & 1 != 0, pixels, ..Picture::default() };
                    Ok(0)
                }
            }
            (CODEC_PICTURE_ROWS, Out::Picture(picture)) if job.arg[3] != 0 => match &job.request {
                Some(client) => picture.separate(job.arg[3], client, &request, data, &mut self.scratch),
                None => Err(Error::STOPPED),
            },
            (CODEC_PICTURE_ROWS, Out::Picture(picture)) => {
                let (line, size) = (picture.stride(), request.in_size());
                let from = (a as usize).saturating_mul(line);
                let fits = line != 0 && size % line == 0 && from.checked_add(size).is_some_and(|end| end <= line * picture.height);
                picture.clear |= b != 0;
                match &job.request {
                    _ if !fits => Err(Error::BAD_VALUE),
                    Some(client) if picture.pixels.is_empty() => pass(&request, data, client, from, &mut self.scratch).map(|()| 0),
                    _ if take(&request, data, &mut picture.pixels[from..from + size]) => Ok(0),
                    _ => Err(Error::BAD_VALUE),
                }
            }
            (CODEC_TEXT_HEAD, Out::Text(text)) => {
                text.encoding = a;
                Ok(0)
            }
            (CODEC_TEXT_PUT, Out::Text(text)) => {
                let (from, size) = (text.bytes.len(), request.in_size());
                if size > 1 << 20 || text.bytes.try_reserve(size).is_err() {
                    Err(Error::TOO_BIG)
                } else {
                    text.bytes.resize(from + size, 0);
                    if take(&request, data, &mut text.bytes[from..]) {
                        if text.bytes.len() > text.limit {
                            // Предел набран. Режем по границе буквы: её байты после первого начинаются с разрядов 10.
                            let mut cut = text.limit;
                            while cut > 0 && text.bytes[cut] & 0xC0 == 0x80 {
                                cut -= 1;
                            }
                            text.bytes.truncate(cut);
                            text.more = true;
                        }
                        Ok(u32::from(text.more))
                    } else {
                        text.bytes.truncate(from);
                        Err(Error::BAD_VALUE)
                    }
                }
            }
            (CODEC_SOUND_PICTURE, Out::Sound(song)) => song.add_picture(&request, data).map(|()| 0),
            (CODEC_SOUND_LEVELS, Out::Sound(song)) => song.add_levels(&request, data).map(|()| 0),
            (CODEC_SOUND_HEAD, Out::Sound(song)) => {
                let mut about = music_about::default();
                let whole = request.in_size() == size_of::<music_about>() && take(&request, data, os::bytes_of_mut(core::slice::from_mut(&mut about)));
                put(&mut about.format, &job.format);
                put(&mut about.name, &job.title);
                about.number = if song.mode == MUSIC_ABOUT { 0 } else { id };
                // Подписей внутри нет, но обычно они есть в имени файла: «Исполнитель - Название.wav».
                if about.title[0] == 0
                    && about.artist[0] == 0
                    && !matches!(job.source, Source::Live(_))
                    && let Some((artist, title)) = os::names::of_song(name_of(&job.path))
                {
                    put(&mut about.artist, &artist);
                    put(&mut about.title, &title);
                }
                if let Source::Live(_) = job.source {
                    (about.length, about.r#loop, about.flags, about.songs) = (0, 0, 0, 1);
                }
                let live = matches!(job.source, Source::Live(_));
                match if whole { song.head(about, live) } else { Err(Error::BAD_VALUE) } {
                    Err(why) => Err(why),
                    // Второй раз модуль рассказывает о песне, когда в файле выбрали другую: программа узнает о ней из ответа на MUSIC_SONG.
                    Ok(()) => {
                        let enough = song.mode == MUSIC_ABOUT;
                        let answered = job.request.take().map(|opened| opened.reply(0, [about.number, 0, 0, 0], os::bytes_of(&[song.about])));
                        if enough || matches!(answered, Some(Err(_))) {
                            // Узнать хотели только это. Или программа ушла, не дождавшись. Работы больше нет.
                            self.jobs.retain(|job| job.id != id);
                            self.workers[at].job = None;
                        }
                        Ok(u32::from(enough))
                    }
                }
            }
            (CODEC_SOUND_PUT | CODEC_SOUND_END, Out::Sound(song)) if job.request.is_none() => {
                let end = request.code() == CODEC_SOUND_END;
                return song.put(request, end);
            }
            (CODEC_SOUND_AT, Out::Sound(song)) => {
                song.at(a);
                Ok(0)
            }
            (CODEC_VIDEO_HEAD, Out::Video(film)) if job.request.is_some() => {
                film.about = os::video::About { frames: a, ticks: b & 65535, scale: b >> 16, rate: c };
                if !film.about.valid() {
                    Err(Error::BAD_VALUE)
                } else {
                    film.waiting = Some(request);
                    if job.request.take().unwrap().reply(0, [id, a, b, c], &[]).is_err() {
                        film.over(Error::STOPPED);
                        self.jobs.retain(|job| job.id != id);
                        self.workers[at].job = None;
                    }
                    return;
                }
            }
            (CODEC_VIDEO_PUT, Out::Video(film)) if job.request.is_none() => return film.put(request, data, &mut self.scratch),
            (CODEC_ARCHIVE_LIST, Out::Archive(pack)) if job.request.is_some() => pack.add(&request, data).map(|()| 0),
            (CODEC_ARCHIVE_HEAD, Out::Archive(pack)) => match job.request.take() {
                Some(opened) => {
                    let [count, size] = pack.told();
                    if opened.reply(0, [id, count, size, a & ARCHIVE_WHOLE], &[]).is_err() {
                        // Программа ушла, не дождавшись: работы больше нет.
                        self.jobs.retain(|job| job.id != id);
                        self.workers[at].job = None;
                    }
                    Ok(0)
                }
                None => Err(Error::BAD_VALUE),
            },
            (CODEC_ARCHIVE_PUT, Out::Archive(pack)) if job.request.is_none() => return pack.put(request),
            (CODEC_ARCHIVE_WAIT, Out::Archive(pack)) if job.request.is_none() => {
                return pack.wait(request, if a == 0 { Ok(()) } else { Err(Error::of(a as i32)) });
            }
            _ => Err(Error::NO_OPERATION),
        };
        let _ = match done {
            Ok(answer) => request.reply(0, [answer, 0, 0, 0], &[]),
            Err(why) => request.refuse(why),
        };
    }
    /// Модуль закрыл связь с нами: закончился сам или упал. Работа, которую он делал, не удалась: скорее всего, виноват её файл.
    fn module_gone(&mut self, client: u32) {
        let Some(at) = self.workers.iter().position(|worker| worker.client == client && client != 0) else { return };
        let worker = self.workers.remove(at);
        os::warn!("format module {} ended by itself", worker.module);
        if let Some(job) = worker.job {
            // Винить файл нельзя: он может быть и цел, а ошибка — в самом модуле.
            self.finish(job, Err(Error::BAD_MODULE));
        }
        self.serve();
    }
    /// Раз в секунду: кого пора снять, кому пора закончиться.
    fn tick(&mut self) {
        let now = os::clock_us();
        // Программа не дождалась ответа и ушла — её работа не нужна.
        self.jobs.retain(|job| !job.request.as_ref().is_some_and(Request::given_up));
        for job in &mut self.jobs {
            match &mut job.out {
                Out::Sound(song) => song.tick(),
                Out::Archive(pack) => pack.tick(),
                _ => {}
            }
            if let Source::Live(live) = &mut job.source {
                live.tick();
            }
        }
        // Модуль стоит, потому что у нас нет места для его звука или байтов эфира, — это не «думает слишком долго»: часы для него не идут.
        for worker in &mut self.workers {
            let held = worker.job.is_some_and(|id| {
                self.jobs.iter().any(|job| {
                    let out = match &job.out {
                        Out::Sound(song) => song.holds(),
                        Out::Archive(pack) => pack.holds(),
                        Out::Video(film) => film.waiting.is_some(),
                        _ => false,
                    };
                    job.id == id && (out || matches!(&job.source, Source::Live(live) if live.waits()))
                })
            });
            if held {
                worker.since = now;
            }
        }
        for worker in &mut self.workers {
            let orphan = worker.job.is_some_and(|id| self.jobs.iter().all(|job| job.id != id));
            worker.alone = if !orphan {
                0
            } else if worker.alone == 0 {
                now
            } else {
                worker.alone
            };
        }
        let mut at = 0;
        while at < self.workers.len() {
            let worker = &self.workers[at];
            let ended = worker.handle.wait(Duration::ZERO).is_ok();
            let silent = worker.client == 0 && now > worker.since + START;
            // Думает слишком долго. Или его работа уже никому не нужна, а он не замечает: о ненужной работе модуль узнаёт при
            // первом же вызове, и раз не узнал — значит, завис. Пока он занят, вся очередь к нему стоит.
            let stuck = worker.job.is_some() && (now > worker.since + LONGEST || (worker.alone != 0 && now > worker.alone + START));
            let idle = worker.waiting.is_some() && now > worker.since + IDLE;
            if !(ended || silent || stuck || idle) {
                at += 1;
                continue;
            }
            let worker = self.workers.remove(at);
            if let Some(request) = worker.waiting.filter(|_| idle && !ended) {
                // Работы давно нет: модуль услышит «хватит» и закончится сам.
                let _ = request.refuse(Error::STOPPED);
                continue;
            }
            if !ended {
                let _ = worker.handle.kill();
            }
            os::warn!(
                "format module {} {}",
                worker.module,
                if stuck {
                    "worked too long and was stopped"
                } else if silent {
                    "did not come for work"
                } else {
                    "ended"
                }
            );
            if let Some(job) = worker.job {
                // О конце модуля мы узнаём двумя путями: отсюда и из `module_gone`, как успеется. Ответ один: сбой в модуле, а не в файле.
                self.finish(job, Err(if stuck { Error::TIMEOUT } else { Error::BAD_MODULE }));
            }
            if silent {
                // Иначе его запускали бы снова и снова.
                self.fail_module(&worker.module, Error::BAD_MODULE);
            }
        }
        self.serve();
    }
}
