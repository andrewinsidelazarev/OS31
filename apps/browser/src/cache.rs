//! Кэш: стили, программы и картинки сайтов, которые лежат на диске, чтобы не качать и не разбирать их второй раз.
//!
//! Общий HTTP-кэш хранит стили, программы и картинки. Ответы для документа и fetch сюда не попадают.
//! Временная копия готового документа открытой вкладки на Tang описана отдельно в snapshot.rs.
//!
//! УМЕНЬШЕННЫЕ КАРТИНКИ. Рядом с файлом картинки лежит она же, уже распакованная и уменьшенная до того размера, в каком её показывали. Разобрать
//! большой JPEG — это доли секунды, а прочитать готовые точки — сотые. Сам файл картинки тоже нужен: по нему спрашивают сайт, не изменилась ли она,
//! и из него делают другой размер.
//!
//! СРОКИ. Храним только то, что сайт разрешил, и столько, сколько он разрешил: об этом он пишет в заголовках ответа. `max-age` — столько секунд
//! ответ годен без вопросов. Срок вышел — спрашиваем сайт: «у меня вот такая копия, она ещё верна?» Копию называет метка `ETag` или время
//! `Last-Modified`. Верна — сайт отвечает «304», и сам файл снова не едет.
//!
//! ГДЕ. На том же диске, где ОС держит свой кэш: какой выбрал человек, а не выбирал — первый по имени из быстрых. Диск самой ОС не годится: flash
//! изнашивается от записи. Нет такого диска — нет и кэша, и всё работает, только чаще ходит в сеть.
//!
//! КАК УСТРОЕН. Каждый ответ — свой файл: `SYSTEM31/CACHE/<вид>/<две буквы>/<шестнадцать букв>`. Папки с двумя буквами нужны, чтобы файлов в каждой
//! было немного: в папке на тысячи файлов диск ищет имя долго. Имя — число, посчитанное из адреса, поэтому списка в
//! памяти нет: хочешь узнать, есть ли ответ, — пробуй открыть файл. В начале файла — заголовок в 1 КБ: до какого времени ответ годен, адрес и
//! заголовки сайта; дальше — само содержимое.
//!
//! ЗАЧЕМ ЕЩЁ. Страница держит в памяти тексты скриптов и файлы картинок «на всякий случай»: вдруг понадобятся снова. Если ответ лежит здесь,
//! память можно освободить, а понадобится — прочитать кусок с диска. Для этого у ответа есть `kept` — то самое число.
use crate::disk::files;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use os::{
    Mutex, Result,
    abi::*,
    alloc::{format, string::String, sync::Weak, vec, vec::Vec},
    bytes_of, bytes_of_mut,
    files::Files,
    settings::Settings,
    thread::{self, Thread},
};
use web::{
    net::{Answer, Kind},
    paint::{ink::Dots, serial},
};

/// Больше этого кэш не занимает, КБ. И десятая часть диска всегда остаётся свободной — так же поступает кэш самой ОС.
const LIMIT: u32 = 100 << 10;
/// Файл больше этого в кэш не кладём: один такой вытеснил бы сотню обычных.
const MOST: usize = 4 << 20;
/// Место под заголовок.
const HEAD: usize = 1024;
/// С этого начинается каждый файл. Дальше — десять цифр: до какой секунды ответ годен.
const MARK: &str = "TSafari 3 ";
const DIGITS: usize = 10;
/// Папки по видам. Порядок важен: место в списке, считая с единицы, — это последние два бита числа `kept`.
const KINDS: [&str; 3] = ["CSS", "JS", "IMG"];
const IMAGE: u64 = 3;
/// Картинку из стольких точек и меньше готовой не храним: разобрать её так же быстро, как открыть ещё один файл.
const SMALL: usize = 64 * 64;
/// Когда ответ брали в последний раз, отмечаем не чаще: лишние записи диску ни к чему.
const DAY: u32 = 86_400;

/// Папка кэша. Пустая — кэша нет.
static HOME: Mutex<String> = Mutex::new(String::new());
/// Сколько ещё можно записать, КБ. Кончилось — до следующего запуска не пишем: тогда и приберёмся.
static ROOM: AtomicU32 = AtomicU32::new(0);
static CLOSING: AtomicBool = AtomicBool::new(false);
static KEEPER: Mutex<Option<Thread<()>>> = Mutex::new(None);

/// Найти диск для кэша и прибраться там. Диск может отвечать не сразу, поэтому это дело отдельного потока, самого неспешного.
pub fn start() {
    work(false);
}
/// Стереть всё, что здесь лежит: человек попросил об этом на странице настроек.
pub fn clear() {
    crate::snapshot::clear();
    work(true);
}
fn work(clear: bool) {
    let mut keeper = KEEPER.lock();
    HOME.lock().clear(); // пока идёт уборка, кэша как будто нет
    let before = keeper.take();
    *keeper = thread::spawn(24 << 10, 1, move || {
        drop(before); // прежняя уборка сначала закончится: ждать её здесь никому не мешает
        let Ok(files) = files() else { return };
        let Some(home) = home(files) else { return };
        tidy(files, &home, clear);
        if !CLOSING.load(Relaxed) {
            *HOME.lock() = home;
        }
    })
    .ok();
}
pub fn stop() {
    CLOSING.store(true, Relaxed);
    HOME.lock().clear();
    *KEEPER.lock() = None;
}
/// Выбор диска — тот же, что у кэша ОС (служба `programs`).
fn home(files: &Files) -> Option<String> {
    let chosen = Settings::open().and_then(|settings| settings.get("programs.cache")).unwrap_or_default();
    let mut all = files.volumes().ok()?;
    if all.iter().any(|volume| volume.state == FILES_VOLUME_UNKNOWN) {
        for volume in all.iter().filter(|volume| volume.state == FILES_VOLUME_UNKNOWN) {
            let _ = files.check(&format!("/{}", volume.name)); // диск ещё не читали: какой он, неизвестно
        }
        all = files.volumes().ok()?;
    }
    all.retain(|volume| volume.state == FILES_VOLUME_READY && !volume.slow && !volume.read_only && !volume.shelf && volume.name != "sys");
    all.sort_by(|one, other| one.name.cmp(&other.name));
    let volume = all.into_iter().find(|volume| chosen.is_empty() || volume.name == chosen)?;
    let mut path = format!("/{}", volume.name);
    let folder = |path: &str| if files.info(path).is_ok_and(|info| info.folder) { Some(()) } else { files.create_folder(path).ok() };
    for name in ["SYSTEM31", "CACHE"] {
        path = format!("{path}/{name}");
        folder(&path)?;
    }
    KINDS.iter().try_for_each(|name| folder(&format!("{path}/{name}")))?;
    Some(path)
}

// ---- Имена ----

/// Число из байтов (FNV-1a, 64 бита).
pub(crate) fn sum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |sum, byte| (sum ^ u64::from(*byte)).wrapping_mul(0x100_0000_01B3))
}
/// Число файла: из адреса, а последние два бита — вид. Ноль поэтому не выйдет никогда: он значит «не в кэше».
fn key(address: &str, kind: Kind) -> Option<u64> {
    let kind = match kind {
        Kind::Other => return None,
        Kind::Style => 1,
        Kind::Script => 2,
        Kind::Picture => IMAGE,
    };
    Some(sum(address.as_bytes()) & !3 | kind)
}
fn place(key: u64) -> Option<String> {
    let home = HOME.lock();
    let kind = KINDS.get((key as usize & 3).wrapping_sub(1))?;
    (!home.is_empty()).then(|| format!("{}/{kind}/{:02x}/{key:016x}", home.as_str(), key >> 56))
}

// ---- Сроки ----

fn seconds() -> u32 {
    let now = crate::engine::now() / 1000.0;
    if now > 1.7e9 { now as u32 } else { 0 } // часы ещё не поставлены
}
/// Ключ включает адрес и тип. Accept-Encoding постоянен и ответ уже
/// распакован. Остальные варианты нельзя выдавать следующему запросу.
fn varies(answer: &Answer) -> bool {
    answer.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("vary"))
        .flat_map(|(_, fields)| fields.split(',')).map(str::trim)
        .any(|field| !field.is_empty() && !field.eq_ignore_ascii_case("accept-encoding"))
}
/// До какой секунды ответ годен без вопросов. `None` — хранить его нельзя или незачем.
fn until(answer: &Answer) -> Option<u32> {
    // Заголовок может встретиться несколько раз: тогда верно всё, что в них написано, вместе.
    let rules: Vec<String> = answer.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("cache-control")).flat_map(|(_, value)| value.split(',')).map(|rule| rule.trim().to_ascii_lowercase()).collect();
    let has = |name: &str| rules.iter().any(|rule| rule == name || rule.starts_with(&format!("{name}=")));
    if has("no-store") || varies(answer) {
        return None;
    }
    let now = seconds();
    let age = rules.iter().filter_map(|rule| rule.strip_prefix("max-age=")).filter_map(|age| age.trim_matches('"').parse::<u32>().ok()).min();
    let date = |name| answer.header(name).and_then(js::std::date::parse_http).map(|date| (date / 1000.0) as u32);
    let ends = if has("no-cache") || now == 0 {
        0
    } else if let Some(age) = age {
        if age == 0 { 0 } else { now.saturating_add(age) }
    } else if answer.header("expires").is_some() {
        date("expires").unwrap_or(0)
    } else {
        // Сайт о сроке промолчал. Принято считать так: что не менялось год, вряд ли изменится сегодня — берём десятую часть, но не больше недели.
        date("last-modified").map_or(0, |changed| now + (now.saturating_sub(changed) / 10).min(7 * DAY))
    };
    let asks = answer.header("etag").is_some() || answer.header("last-modified").is_some();
    (asks || ends > now).then_some(ends)
}

// ---- Файл ----

struct Head {
    until: u32,
    /// Число из содержимого картинки: по нему видно, из этого ли файла сделана уменьшенная.
    stamp: u64,
    /// Метка и время, которыми спрашивают сайт.
    tag: String,
    changed: String,
    headers: Vec<(String, String)>,
}
/// Заголовок файла. Лишнее отбрасываем: важно, чтобы он поместился.
fn head(address: &str, until: u32, stamp: u64, answer: &Answer) -> Option<Vec<u8>> {
    let mut text = format!("{MARK}{until:0DIGITS$} {stamp:016x}\n{address}\n");
    // Печенье кладём, только когда сайт прислал его сам, а не каждый раз, когда берём ответ с диска. Размер и сжатие относятся к передаче.
    const SKIP: [&str; 11] = ["set-cookie", "content-length", "content-encoding", "transfer-encoding", "connection", "keep-alive", "date", "server", "pragma", "alt-svc", "strict-transport-security"];
    for (name, value) in &answer.headers {
        if !SKIP.contains(&name.to_ascii_lowercase().as_str()) && text.len() + name.len() + value.len() + 3 < HEAD {
            text += &format!("{name}:{value}\n");
        }
    }
    let mut data = text.into_bytes();
    if data.len() >= HEAD {
        return None; // один адрес длиннее заголовка: такие и повторяются редко
    }
    data.resize(HEAD, 0);
    Some(data)
}
fn parse(data: &[u8], address: Option<&str>) -> Option<Head> {
    let text = core::str::from_utf8(data).ok()?.trim_end_matches('\0');
    let mut lines = text.lines();
    let (until, stamp) = lines.next()?.strip_prefix(MARK)?.split_once(' ')?;
    let (until, stamp) = (until.parse().ok()?, u64::from_str_radix(stamp, 16).ok()?);
    let own = lines.next()?;
    if address.is_some_and(|address| address != own) {
        return None; // другой адрес с тем же числом
    }
    let headers: Vec<(String, String)> = lines.filter_map(|line| line.split_once(':')).map(|(name, value)| (name.into(), value.into())).collect();
    let get = |want: &str| headers.iter().find(|(name, _)| name.eq_ignore_ascii_case(want)).map_or(String::new(), |(_, value)| value.clone());
    Some(Head { until, stamp, tag: get("etag"), changed: get("last-modified"), headers })
}

// ---- Чем пользуется сеть ----

/// Что в кэше есть по этому адресу.
pub enum Found {
    /// Годный ответ.
    Fresh(Answer),
    /// Ответ, о котором надо спросить сайт: метка и время.
    Old { tag: String, changed: String },
}
/// Заголовок файла. `address` — чьим он должен быть.
fn look(key: u64, address: Option<&str>) -> Option<Head> {
    let file = files().ok()?.file(&place(key)?, FILES_FOR_READ).ok()?;
    let mut data = vec![0; HEAD];
    (file.read_at(0, &mut data).ok()? == HEAD).then(|| parse(&data, address))?
}
/// `ask` — человек нажал «Обновить»: спросить сайт, даже если срок ещё не вышел.
pub fn find(address: &str, kind: Kind, ask: bool) -> Option<Found> {
    let key = key(address, kind)?;
    let head = look(key, Some(address))?;
    if !ask && head.until > seconds() { answer(key, head).map(Found::Fresh) } else { Some(Found::Old { tag: head.tag, changed: head.changed }) }
}
fn answer(key: u64, head: Head) -> Option<Answer> {
    let body = body(key)?;
    let _ = touch(&place(key)?);
    Some(Answer { status: 200, reason: String::new(), headers: head.headers, body, kept: key, away: 0, no_memory: false })
}
/// Отметить, что ответ сегодня брали: старые, которые давно никому не нужны, уборка выбросит первыми.
fn touch(path: &str) -> Result {
    let now = seconds();
    let files = files()?;
    if now != 0 && files.info(path)?.modified.saturating_add(DAY) < now {
        files.set(path, Some(now), None)?;
    }
    Ok(())
}
/// Сайт сказал, что копия верна: взять её и записать новый срок.
pub fn same(address: &str, kind: Kind, news: &Answer) -> Option<Answer> {
    let key = key(address, kind)?;
    let path = place(key)?;
    if varies(news) {
        // Сервер мог впервые назвать Vary при перепроверке старого ответа.
        let _ = files().ok()?.remove(&path);
        return None;
    }
    let head = renew(address, &path, news)?;
    answer(key, head)
}
fn renew(address: &str, path: &str, news: &Answer) -> Option<Head> {
    let files = files().ok()?;
    let file = files.file(path, FILES_FOR_READ | FILES_FOR_WRITE).ok()?;
    let mut data = vec![0; HEAD];
    if file.read_at(0, &mut data).ok()? != HEAD {
        return None;
    }
    let head = parse(&data, Some(address))?;
    let ends = until(news).unwrap_or(0);
    if ends != head.until {
        file.write_at(MARK.len() as u64, format!("{ends:0DIGITS$}").as_bytes()).ok()?;
    }
    file.close().ok()?;
    Some(head)
}
/// Положить ответ в кэш, если сайт не против. У ответа появляется `kept`.
pub fn keep(address: &str, kind: Kind, answer: &mut Answer) {
    if answer.status != 200 || answer.body.is_empty() || answer.body.len() > MOST {
        return;
    }
    let Some(key) = key(address, kind) else { return };
    let Some(path) = place(key) else { return };
    if varies(answer) {
        if let Ok(files) = files() { let _ = files.remove(&path); }
        return;
    }
    let Some(until) = until(answer) else { return };
    // Сайт мог прислать то же самое ещё раз: Apache, например, забывает ответить «304», если сжимает на лету. Тогда писать нечего.
    let tag = answer.header("etag").unwrap_or("");
    if !tag.is_empty()
        && let Some(size) = files().ok().and_then(|files| files.info(&path).ok()).map(|info| info.size)
        && size == (HEAD + answer.body.len()) as u64
        && look(key, Some(address)).is_some_and(|head| head.tag == tag)
        && renew(address, &path, answer).is_some()
    {
        answer.kept = key;
        return;
    }
    let stamp = if kind == Kind::Picture { sum(&answer.body) } else { 0 };
    let Some(head) = head(address, until, stamp, answer) else { return };
    if write(&path, &[&head, &answer.body]) {
        answer.kept = key;
    }
}
/// Записать файл из нескольких кусков, если место ещё есть.
fn write(path: &str, parts: &[&[u8]]) -> bool {
    let size = (parts.iter().map(|part| part.len()).sum::<usize>() >> 10) as u32 + 1;
    if ROOM.load(Relaxed) < size {
        return false;
    }
    match put(path, parts) {
        Ok(()) => {
            let _ = ROOM.try_update(Relaxed, Relaxed, |room| Some(room.saturating_sub(size)));
            true
        }
        Err(why) => {
            os::warn!("a file is not cached: {:?}", why);
            false
        }
    }
}
fn put(path: &str, parts: &[&[u8]]) -> Result {
    let files = files()?;
    let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
    let (file, part) = match files.fresh(path) {
        Err(os::Error::NOT_FOUND) => {
            // Папку в этот же миг могла создать другая рука.
            let made = files.create_folder(folder);
            if made.is_err() && !files.info(folder).is_ok_and(|info| info.folder) {
                return made;
            }
            files.fresh(path)?
        }
        done => done?,
    };
    let mut at = 0;
    let mut each = parts.iter();
    let done = each.try_for_each(|part| {
        at += part.len() as u64;
        file.write_at(at - part.len() as u64, part)
    });
    let done = done.and_then(|()| file.close()).and_then(|()| files.replace(&part, path));
    if done.is_err() {
        let _ = files.remove(&part);
    }
    done
}

// ---- Чем пользуется страница ----

/// Кусок содержимого с места `at`. `false` — не прочлось: диск вынули.
pub fn read(key: u64, at: usize, to: &mut [u8]) -> bool {
    let mut part = || {
        let files = files().ok()?;
        let file = files.file(&place(key)?, FILES_FOR_READ).ok()?;
        let mut done = 0;
        while done < to.len() {
            match file.read_at((HEAD + at + done) as u64, &mut to[done..]) {
                Ok(got) if got > 0 => done += got,
                _ => return None,
            }
        }
        Some(())
    };
    part().is_some()
}
/// Содержимое целиком.
pub fn body(key: u64) -> Option<Vec<u8>> {
    let size = files().ok()?.info(&place(key)?).ok()?.size as usize;
    let size = size.checked_sub(HEAD).filter(|size| *size <= MOST)?;
    os::fits(size).ok()?;
    let mut data = vec![0; size];
    read(key, 0, &mut data).then_some(data)
}

// ---- Уменьшенные картинки ----

/// Начало файла: из чего сделана картинка, её размер и есть ли у неё прозрачность. Дальше — точки, потом непрозрачность каждой.
fn title(stamp: u64, width: u32, height: u32, mask: u8) -> Vec<u8> {
    let mut data = format!("TSafari dots 1 {stamp:016x} {width} {height} {}\n", mask).into_bytes();
    data.resize(TITLE, 0);
    data
}
const TITLE: usize = 64;
/// Число из содержимого картинки и место, где лежит она же размером `width`×`height`.
fn small(key: u64, width: u32, height: u32) -> Option<(u64, String)> {
    let stamp = look(key, None)?.stamp;
    // Имя зависит от содержимого: сменилась картинка — у новой и файл другой, а старый выбросит уборка.
    place(sum(format!("{key:x} {stamp:x} {width} {height}").as_bytes()) & !3 | IMAGE).map(|path| (stamp, path))
}
/// Готовые точки картинки, если такой размер уже делали.
pub fn dots(pool: &web::paint::pool::Pool, key: u64, width: u32, height: u32) -> Option<Dots> {
    let count = width as usize * height as usize;
    if count <= SMALL {
        return None;
    }
    let (stamp, path) = small(key, width, height)?;
    let file = files().ok()?.file(&path, FILES_FOR_READ).ok()?;
    let fill = |at: usize, to: &mut [u8]| {
        let mut done = 0;
        while done < to.len() {
            match file.read_at((at + done) as u64, &mut to[done..]) {
                Ok(got) if got > 0 => done += got,
                _ => return None,
            }
        }
        Some(())
    };
    let mut head = [0; TITLE];
    fill(0, &mut head)?;
    let kind = (0..=2).find(|&v| head == *title(stamp,width,height,v))?;
    let mask = match kind { 0 => 0, 1 => count, _ => count.div_ceil(2) };
    if file.size() != (TITLE + count * 2 + mask) as u64 {
        return None;
    }
    let mut dots = pool.block::<u16>(count)?;
    dots.fill_zero(count);
    fill(TITLE, bytes_of_mut(&mut dots))?;
    let mut solid = None;
    if mask > 0 {
        let shrink = kind == 1 && count >= 256 * 256;
        let n = if shrink { count.div_ceil(2) } else { mask };
        let mut parts = pool.block::<u8>(n)?;
        parts.fill_zero(n);
        if shrink {
            // Старый A8 читаем по частям. Упаковка та же, что у picture.
            let mut chunk = [0u8; 2048];
            for start in (0..count).step_by(chunk.len()) {
                let bytes = (count-start).min(chunk.len());
                fill(TITLE+count*2+start,&mut chunk[..bytes])?;
                for (i,pair) in chunk[..bytes].chunks(2).enumerate() {
                    let a4 = |a:u8| ((a as u16 + 8)/17) as u8;
                    parts[start/2+i] = a4(pair[0]) | a4(pair.get(1).copied().unwrap_or(0))<<4;
                }
            }
        } else { fill(TITLE + count * 2, &mut parts)?; }
        solid = Some(parts);
    }
    drop(file);
    let _ = touch(&path);
    Some(Dots { serial: serial(), width: width as usize, height: height as usize, stride: width as usize, dots, solid })
}
/// Положить готовые точки рядом с файлом картинки. Страница за это время могла их отпустить — значит, памяти мало и хранить уже нечего.
pub fn keep_dots(key: u64, dots: &Weak<Dots>) {
    let Some(dots) = dots.upgrade().filter(|dots| dots.dots.len() > SMALL) else { return };
    let (width, height) = (dots.width as u32, dots.height as u32);
    let Some((stamp, path)) = small(key, width, height) else { return };
    let mask = dots.mask().unwrap_or(&[]);
    let count = dots.width * dots.height;
    if dots.stride != dots.width || dots.dots.len() < count { return }
    let kind = if mask.is_empty() { 0 } else if mask.len()==count { 1 } else { 2 };
    write(&path, &[&title(stamp, width, height, kind), bytes_of(&dots.dots[..count]), mask]);
}

// ---- Уборка ----

/// Выбросить недописанное и, если кэш стал велик, то, что дольше всех не брали. Память под список файлов не нужна: сначала считаем, сколько
/// занимают файлы каждого возраста, а потом удаляем всё, что старше найденной границы.
fn tidy(files: &Files, home: &str, clear: bool) {
    const AGES: usize = 64;
    let now = seconds();
    // Возраст: сегодня, вчера… два месяца и старше.
    let age = |modified: u32| (now.saturating_sub(modified) / DAY).min(AGES as u32 - 1) as usize;
    let mut sums = [0u32; AGES];
    let mut folders = Vec::new();
    for kind in KINDS {
        let _ = files.each(&format!("{home}/{kind}"), |name, info| {
            if info.folder && name.len() == 2 {
                folders.push(format!("{home}/{kind}/{name}"));
            }
        });
    }
    let mut broken = Vec::new();
    for folder in &folders {
        if CLOSING.load(Relaxed) {
            return;
        }
        let _ = files.each(folder, |name, info| {
            if name.len() == 16 {
                sums[age(info.modified)] += (info.size >> 10) as u32 + 1;
            } else if name.ends_with(".part") {
                broken.push(format!("{folder}/{name}"));
            }
        });
    }
    broken.iter().for_each(|path| {
        let _ = files.remove(path);
    });
    let all: u32 = sums.iter().sum();
    let most = match files.space(home) {
        _ if clear => 0,
        Ok((total, free)) => LIMIT.min((all + free).saturating_sub(total / 10)),
        Err(_) => LIMIT,
    };
    if !clear && all <= most / 4 * 3 {
        return ROOM.store(most - all, Relaxed);
    }
    // Убираем с запасом: иначе уборка понадобилась бы при каждом запуске.
    let (mut left, mut edge) = (0, 0);
    while edge < AGES && left + sums[edge] <= most / 2 {
        left += sums[edge];
        edge += 1;
    }
    let mut freed = 0;
    for folder in &folders {
        if CLOSING.load(Relaxed) {
            return;
        }
        let mut old = Vec::new();
        let _ = files.each(folder, |name, info| {
            if name.len() == 16 && age(info.modified) >= edge {
                old.push((format!("{folder}/{name}"), (info.size >> 10) as u32 + 1));
            }
        });
        for (path, size) in old {
            if files.remove(&path).is_ok() {
                freed += size;
            }
        }
    }
    let left = all.saturating_sub(freed);
    ROOM.store(if clear { LIMIT } else { most }.saturating_sub(left), Relaxed);
    os::info!("the page cache gave back {} KB, {} KB left", freed, left);
}
