//! Обои: картинка на самом нижнем этаже, под значками и виджетами.
//!
//! Разбирает файл служба `pictures`, а здесь — свой поток: большая фотография читается секунды, и всё это время стол живой. Готовые
//! точки поток держит у себя, только пока копирует их на диск ОС: это почти два мегабайта, а память у всех программ одна. Окну не
//! хватило памяти Tang — служба экрана забирает лист обоев (`SCREEN_SPARE`), и на столе остаётся цвет темы; освободилось место —
//! обои возвращаются из копии. Читается она полосами по 32 КБ и так же уходит на экран: картинки целиком в памяти нет. Не вышло
//! записать копию — тогда точки остаются в памяти.
//!
//! КОПИЯ НА ДИСКЕ ОС (решение пользователя 27.12.2026: «обои должны храниться во флеш-памяти ESP, т.к. другие носители могут
//! извлечь»). Картинку человек выбирает где угодно — на карте Evo, на диске Nemo. Прочитав её, поток кладёт готовые точки во
//! весь экран в файл `/sys/shell/wallpaper.raw` на диске самой ОС. Дальше обои берутся оттуда: карту можно вынуть, а после
//! включения они появляются сразу, не дожидаясь дисков Evo. Копия одна: выбрали другую картинку — она заменяет прежнюю,
//! убрали обои — файл стирается. Исходный файл читается заново, только если он изменился (другие размер или время) или
//! изменилось то, как его показывать. Экран меньше полного (масштаб 95 и 90 %) получает ту же копию, уменьшенную здесь же.
use os::{
    Error, Mutex, Result,
    abi::*,
    alloc::{string::String, vec, vec::Vec},
    files::{File, Files},
    picture::Picture,
    screen::{Rect, Screen, Steps},
    worker::Worker,
};

/// Ниже всех этажей, какие бывают у виджетов.
const FLOOR: i32 = -1_000_000;

/// Какими обои должны быть. Делать одно и то же дважды не страшно: всё, что уже так, остаётся как есть.
pub struct Job {
    /// Пусто — без обоев.
    pub path: String,
    pub size: (i32, i32),
    /// Показать целиком, а не заполнить весь экран.
    pub inside: bool,
    /// Цвет под прозрачным.
    pub under: u32,
    /// Который раз поднят экран: сменилось — прежнего листа уже нет.
    pub raised: u32,
    /// Файл в прошлый раз не прочитался — попробовать ещё раз.
    pub again: bool,
    /// Обои только что выбрали: о неудаче сказать.
    pub loud: bool,
}
pub struct Done {
    /// Обои есть. Даже если сейчас их место занято окнами.
    pub here: bool,
    /// Почему файл не прочитался, и надо ли об этом говорить.
    pub trouble: Option<(Error, String, bool)>,
}
pub static WALL: Worker<Job, Done> = Worker::new();

#[derive(Default)]
struct Kept {
    screen: Option<Screen>,
    path: String,
    size: (i32, i32),
    inside: bool,
    under: u32,
    raised: u32,
    /// Какая картинка на столе: ширина и высота — для полного экрана, — есть ли прозрачное. `None` — обоев нет.
    shape: Option<(i32, i32, bool)>,
    /// Её точки, если они ещё нужны: не отнесены на экран или копии на диске ОС нет.
    picture: Option<Picture>,
    /// Копия на диске ОС есть.
    copied: bool,
    sheet: Option<u32>,
}
static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

pub fn wall(job: Job, tell: &dyn Fn(Done)) {
    let mut kept = KEPT.lock();
    let kept = kept.get_or_insert_default();
    if kept.raised != job.raised {
        kept.raised = job.raised;
        // Экран поднят заново: листов, что были на нём раньше, уже нет. Но наш лист мог появиться и ПОСЛЕ подъёма: прошлое дело
        // читало большую картинку секунды, а экран за это время сменился (выбрали масштаб 95 % и тут же вернули 100 %). Такой
        // лист жив, виден и занимает память Tang — из-за него новой картинке не хватало места, и на экране оставалась прежняя,
        // меньшего размера. Поэтому закрываем его сами. Номера листов служба экрана не повторяет: чужой лист так не закрыть,
        // а если нашего уже нет — придёт отказ, и только.
        if let (Some(number), Some(screen)) = (kept.sheet.take(), &kept.screen) {
            let _ = screen.close(number);
        }
    }
    let recolored = kept.under != job.under && kept.shape.is_some_and(|(.., clear)| clear);
    let mut old = None; // прежние обои лежат, пока не готовы новые
    if kept.path != job.path || (kept.size, kept.inside) != (job.size, job.inside) || recolored || (job.again && kept.shape.is_none()) {
        old = kept.sheet.take();
        kept.picture = None; // сначала отдать память прежних
        let fresh = if job.path.is_empty() {
            forget(); // обоев больше нет — их копия на диске ОС тоже не нужна
            Ok(None)
        } else {
            prepared(&job).map(Some)
        };
        let trouble = fresh.as_ref().err().map(|&error| (error, job.path.clone(), job.loud));
        kept.keep(fresh.unwrap_or(None));
        (kept.path, kept.size, kept.inside, kept.under) = (job.path, job.size, job.inside, job.under);
        tell(Done { here: kept.shape.is_some(), trouble });
    }
    if let Err(error) = kept.show(old)
        && error != Error::NO_MEMORY
    {
        os::warn!("cannot show the wallpaper: {error}"); // экран как раз поднимается: оболочка попросит снова
    }
}
impl Kept {
    /// Запомнить прочитанную картинку: её точки и есть ли копия.
    fn keep(&mut self, fresh: Option<Ready>) {
        self.shape = fresh.as_ref().map(|ready| ready.shape);
        (self.picture, self.copied) = fresh.map_or((None, false), |ready| (ready.picture, ready.copied));
    }
    /// Привести экран в согласие с тем, что есть.
    fn show(&mut self, mut old: Option<u32>) -> Result {
        let screen = match self.screen.take() {
            Some(screen) => screen,
            None => Screen::open()?,
        };
        let done = self.lay(&screen, &mut old);
        if let Some(number) = old {
            let _ = screen.close(number);
        }
        self.screen = Some(screen);
        // Пока рисовали, окну понадобилась память, и экран забрал у нас лист. Это не беда: окно закроется — оболочка попросит обои снова.
        let done = if done == Err(Error::BAD_VALUE) { Err(Error::NO_MEMORY) } else { done };
        // На экране — значит, точки больше не нужны: понадобятся — возьмём из копии.
        if self.sheet.is_some() && self.copied {
            self.picture = None;
        }
        done
    }
    fn lay(&mut self, screen: &Screen, old: &mut Option<u32>) -> Result {
        let Some(shape) = self.shape else { return Ok(()) };
        // Пока картинку готовили, экран могли поднять заново, другого размера. Лист прежнего размера там не нужен: он занял бы память, а оболочка
        // уже просит обои для нового экрана.
        if late(screen, self.raised) {
            return Ok(());
        }
        let (width, height) = fitted(shape, self.size);
        // Картинка меньше экрана встаёт посередине; вокруг — цвет темы.
        let (x, y) = ((self.size.0 - width) / 2, (self.size.1 - height) / 2);
        let put = |number| screen.place(number, x, y, FLOOR);
        if self.sheet.is_some_and(|number| put(number).is_ok()) {
            return Ok(());
        }
        self.sheet = None;
        // Рисуем за краем экрана, а на место ставим готовое. Край — у самого большого экрана: пока рисуем, наш могут поднять заново, уже другого
        // размера, и недорисованный лист оказался бы на виду. Для двух картинок сразу места может не быть. Место просим раньше, чем читаем
        // копию: не дадут — и читать незачем.
        let at = Rect::new(FULL.0, 0, width, height);
        let mut place = screen.picture(FLOOR, at, true);
        if place == Err(Error::NO_MEMORY)
            && let Some(number) = old.take()
        {
            let _ = screen.close(number);
            place = screen.picture(FLOOR, at, true);
        }
        let number = place?;
        // Точек в памяти нет — они в копии на диске ОС. Она ещё та? Если нет, картинка читается заново, а вышла другой — значит,
        // файл успели подменить: оболочка попросит снова.
        let ready = if self.picture.is_some() { Ok(()) } else { self.again() };
        let shown = match ready {
            Ok(()) if self.shape == Some(shape) => self.paint(screen, number, (width, height)).and_then(|()| put(number)),
            Ok(()) => Err(Error::BAD_VALUE),
            Err(why) => Err(why),
        };
        if shown.is_ok() {
            self.sheet = Some(number);
        } else {
            let _ = screen.close(number);
        }
        if late(screen, self.raised) { Ok(()) } else { shown }
    }
    /// Подготовить ту же картинку ещё раз.
    fn again(&mut self) -> Result {
        let fresh = prepared(&self.job())?;
        self.keep(Some(fresh));
        Ok(())
    }
    fn job(&self) -> Job {
        Job { path: self.path.clone(), size: self.size, inside: self.inside, under: self.under, raised: self.raised, again: false, loud: false }
    }
    /// Перенести точки на лист: из памяти или, если их там нет, с диска ОС.
    fn paint(&self, screen: &Screen, number: u32, size: (i32, i32)) -> Result {
        let files = Files::open()?;
        let mut rows = match &self.picture {
            Some(picture) => Rows::held(picture),
            None => load(&files, &self.job(), None, false).ok_or(Error::NOT_FOUND)?,
        };
        lay(screen, number, &mut rows, size, &|| late(screen, self.raised))
    }
}
/// Экран с тех пор подняли заново: эти обои уже не нужны, для нового оболочка попросит другие.
fn late(screen: &Screen, raised: u32) -> bool {
    screen.state().is_ok_and(|state| state.raised != raised)
}
/// Размер картинки на этом экране: копия сделана для полного, на меньшем (масштаб 95 и 90 %) она во столько же раз меньше.
fn fitted((width, height, _): (i32, i32, bool), screen: (i32, i32)) -> (i32, i32) {
    ((width * screen.0 / FULL.0).max(1), (height * screen.1 / FULL.1).max(1))
}

// ---- Копия на диске ОС ----

/// Экран ОС целиком. Копия делается под него; меньший экран (масштаб 95 и 90 %) получает её уменьшенной.
const FULL: (i32, i32) = (1280, 720);
const FOLDER: &str = "/sys/shell";
const COPY: &str = "/sys/shell/wallpaper.raw";
/// Файл копии: метка, девять чисел по четыре байта (версия, ширина, высота, «целиком», «есть прозрачное», цвет под
/// прозрачным, размер и время исходного файла, длина его пути), путь исходного файла и сами точки.
const MARK: &[u8; 8] = b"OS31WALL";
const HEAD: usize = 8 + 9 * 4;
/// По стольку байтов читаем и пишем за один вызов службы файлов.
const PIECE: usize = 32 * 1024;

/// Обои, готовые к показу.
struct Ready {
    /// Ширина, высота, есть ли прозрачное.
    shape: (i32, i32, bool),
    /// Точки, если картинку только что прочитали. Иначе они лежат в копии.
    picture: Option<Picture>,
    copied: bool,
}
/// Строки точек обоев: из памяти или из копии на диске ОС. Из копии читается полоса в 32 КБ.
struct Rows<'f> {
    width: i32,
    height: i32,
    clear: bool,
    stride: usize,
    from: From<'f>,
}
enum From<'f> {
    Memory(&'f [u8]),
    /// Файл, где в нём начинаются точки, прочитанная полоса и номер её первой строки.
    Disk {
        file: File<'f>,
        begin: usize,
        band: Vec<u8>,
        first: usize,
    },
}
impl<'f> Rows<'f> {
    fn held(picture: &'f Picture) -> Rows<'f> {
        Rows { width: picture.width, height: picture.height, clear: picture.clear, stride: picture.stride(), from: From::Memory(&picture.pixels) }
    }
    /// Несколько строк подряд, начиная с этой. Просить не больше, чем есть в полосе.
    fn rows(&mut self, from: usize, count: usize) -> Result<&[u8]> {
        let (stride, size) = (self.stride, count * self.stride);
        match &mut self.from {
            From::Memory(pixels) => Ok(&pixels[from * stride..][..size]),
            From::Disk { file, begin, band, first } => {
                if from < *first || (from - *first) * stride + size > band.len() {
                    band.resize((self.height as usize - from).min(PIECE / stride) * stride, 0);
                    *first = from;
                    if file.read_at((*begin + from * stride) as u64, band)? != band.len() {
                        band.clear(); // файл короче, чем обещал: запись когда-то оборвалась
                        return Err(Error::BAD_VALUE);
                    }
                }
                Ok(&band[(from - *first) * stride..][..size])
            }
        }
    }
}

/// Обои для этого задания: с диска ОС, а если копии нет или она не та — из исходного файла (и тогда копия обновляется).
fn prepared(job: &Job) -> Result<Ready> {
    let files = Files::open()?;
    // Исходный файл на месте? Его размер и время скажут, с этой ли картинки сделана копия. Нет его (карту вынули) — берём
    // копию, какая есть.
    let source = files.info(&job.path).ok().map(|info| (info.size as u32, info.modified));
    let kept = |rows: Rows| Ready { shape: (rows.width, rows.height, rows.clear), picture: None, copied: true };
    if let Some(rows) = load(&files, job, source, true) {
        return Ok(kept(rows));
    }
    let how = if job.inside { Picture::inside } else { Picture::cover };
    match how(&job.path, FULL.0, FULL.1, job.under) {
        Ok(picture) => {
            let saved = save(&files, job, source.unwrap_or_default(), &picture);
            if let Err(error) = saved {
                os::warn!("cannot keep the wallpaper on the OS disk: {error}"); // показать её это не мешает
            }
            Ok(Ready { shape: (picture.width, picture.height, picture.clear), picture: Some(picture), copied: saved.is_ok() })
        }
        // Исходный файл не читается, а копия этой картинки есть, пусть и не совсем та (другой цвет под прозрачным):
        // лучше она, чем пустой стол.
        Err(error) => load(&files, job, None, false).map(kept).ok_or(error),
    }
}
/// Число из четырёх байтов заголовка: младший байт — первый.
fn word(bytes: &[u8], place: usize) -> u32 {
    u32::from_le_bytes([bytes[place], bytes[place + 1], bytes[place + 2], bytes[place + 3]])
}
/// Открыть копию на диске ОС, если она сделана с этой картинки и так, как сейчас нужно. `exact` — строго: тот же цвет под
/// прозрачным и, если исходный файл на месте (`source` — его размер и время), тот же файл.
fn load<'f>(files: &'f Files, job: &Job, source: Option<(u32, u32)>, exact: bool) -> Option<Rows<'f>> {
    let file = files.file(COPY, FILES_FOR_READ).ok()?;
    let mut head = [0; HEAD];
    if file.read_at(0, &mut head).ok()? != HEAD || &head[..8] != MARK || word(&head, 8) != 1 {
        return None;
    }
    let number = |place: usize| word(&head, 8 + place * 4);
    let (width, height, inside, clear, under) = (number(1) as i32, number(2) as i32, number(3) != 0, number(4) != 0, number(5));
    let (made_from, path_size) = ((number(6), number(7)), number(8) as usize);
    if width <= 0 || height <= 0 || width > FULL.0 || height > FULL.1 || path_size > 1024 || inside != job.inside {
        return None;
    }
    let mut path = vec![0; path_size];
    if file.read_at(HEAD as u64, &mut path).ok()? != path_size || path != job.path.as_bytes() {
        return None;
    }
    if exact && (clear && under != job.under || source.is_some_and(|source| source != made_from)) {
        return None;
    }
    let (stride, begin) = ((width as usize * 2).next_multiple_of(4), HEAD + path_size);
    // Файл короче, чем обещал, — запись когда-то оборвалась.
    let whole = file.size() >= (begin + stride * height as usize) as u64;
    whole.then(|| Rows { width, height, clear, stride, from: From::Disk { file, begin, band: Vec::new(), first: 0 } })
}
/// Положить готовую картинку на диск ОС. Сначала — рядом, под другим именем: оборвётся запись — прежняя копия цела.
fn save(files: &Files, job: &Job, source: (u32, u32), picture: &Picture) -> Result {
    match files.create_folder(FOLDER) {
        Ok(()) | Err(Error::EXISTS) => {}
        Err(error) => return Err(error),
    }
    let part = "/sys/shell/wallpaper.part";
    let numbers =
        [1, picture.width as u32, picture.height as u32, job.inside.into(), picture.clear.into(), job.under, source.0, source.1, job.path.len() as u32];
    let mut head = Vec::with_capacity(HEAD + job.path.len());
    head.extend_from_slice(MARK);
    numbers.iter().for_each(|number| head.extend_from_slice(&number.to_le_bytes()));
    head.extend_from_slice(job.path.as_bytes());
    let file = files.file(part, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?;
    file.write_at(0, &head)?;
    let mut at = head.len() as u64;
    for piece in picture.pixels.chunks(PIECE) {
        file.write_at(at, piece)?;
        at += piece.len() as u64;
    }
    file.close()?;
    files.replace(part, COPY)
}
/// Обои убрали: копия больше не нужна. Нет её — не беда.
fn forget() {
    if let Ok(files) = Files::open() {
        let _ = files.remove(COPY);
    }
}
/// Нарисовать обои на листе такого размера. Экран меньше полного получает ту же картинку, уменьшенную во столько же раз. Точка
/// нового размера — смесь четырёх соседних старых, взятых с весами по расстоянию: так наклонные линии не идут ступеньками.
///
/// Точка — два байта, RGB565: пять разрядов красного, шесть зелёного, пять синего. Смешивать их можно только порознь.
///
/// `late` — рисунок уже не нужен: бросить на полпути.
fn lay(screen: &Screen, number: u32, from: &mut Rows, (width, height): (i32, i32), late: &dyn Fn() -> bool) -> Result {
    if (width, height) == (from.width, from.height) {
        return send(screen, number, (width, height), late, &mut |first, count, band| {
            band.extend_from_slice(from.rows(first, count)?);
            Ok(())
        });
    }
    let old = from.stride;
    // Середина новой точки в старой картинке, в 1/256 точки: целая часть — левый (верхний) сосед, остаток — вес правого (нижнего).
    let place = |new: i32, all_new: i32, all_old: i32| {
        let at = ((2 * i64::from(new) + 1) * i64::from(all_old) * 128 / i64::from(all_new) - 128).clamp(0, (i64::from(all_old) - 1) * 256);
        ((at / 256) as usize, (at % 256) as u32)
    };
    let columns: Vec<(usize, u32)> = (0..width).map(|x| place(x, width, from.width)).collect();
    let (last_row, last_column) = (from.height as usize - 1, from.width as usize - 1);
    send(screen, number, (width, height), late, &mut |first, count, band| {
        for y in first..first + count {
            let (top, down) = place(y as i32, height, last_row as i32 + 1);
            let below = usize::from(top < last_row) * old;
            let two = from.rows(top, if below == 0 { 1 } else { 2 })?;
            let dot = |at: usize| u32::from(u16::from_le_bytes([two[at], two[at + 1]]));
            for &(left, across) in &columns {
                let right = (left + 1).min(last_column);
                let four = [dot(left * 2), dot(right * 2), dot(below + left * 2), dot(below + right * 2)];
                // Один цвет из четырёх точек: сначала смешать по горизонтали, потом по вертикали.
                let mix = |shift: u32, mask: u32| {
                    let part = |dot: u32| dot >> shift & mask;
                    let upper = part(four[0]) * (256 - across) + part(four[1]) * across;
                    let lower = part(four[2]) * (256 - across) + part(four[3]) * across;
                    (upper * (256 - down) + lower * down + 32768) >> 16
                };
                band.extend_from_slice(&((mix(11, 31) << 11 | mix(5, 63) << 5 | mix(0, 31)) as u16).to_le_bytes());
            }
            band.resize(band.len().next_multiple_of(4), 0);
        }
        Ok(())
    })
}

/// Перенести готовые точки на лист с картинкой — по частям: одна просьба к службе экрана не длиннее восьми тысяч байтов.
pub fn upload(screen: &Screen, number: u32, picture: &Picture) -> Result {
    let mut rows = Rows::held(picture);
    lay(screen, number, &mut rows, (picture.width, picture.height), &|| false)
}
/// `fill` дописывает в полосу столько-то строк, начиная с этой.
fn send(
    screen: &Screen,
    number: u32,
    (width, height): (i32, i32),
    late: &dyn Fn() -> bool,
    fill: &mut dyn FnMut(usize, usize, &mut Vec<u8>) -> Result,
) -> Result {
    let rows = (8000 / (width as usize * 2).next_multiple_of(4)).max(1);
    let (mut steps, mut band) = (Steps::new(), Vec::new());
    for first in (0..height as usize).step_by(rows) {
        if late() {
            return Err(Error::BAD_VALUE);
        }
        let count = rows.min(height as usize - first);
        band.clear();
        fill(first, count, &mut band)?;
        steps.clear();
        steps.pixels(Rect::new(0, first as i32, width, count as i32), &band);
        screen.draw(number, &steps)?;
    }
    Ok(())
}
