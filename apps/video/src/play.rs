//! Диск и звук — в одном потоке, декодирование картинок — в другом.
//! Время ведёт AUDIO_STATE. Если экран отстал, пропускаем картинки, звук не выбрасываем.
use core::{sync::atomic::{AtomicUsize, Ordering}, time::Duration};
use os::{
    Call, Error, Mutex, Result, Service, abi::*,
    alloc::{collections::VecDeque, string::String, sync::Arc, vec::Vec},
    picture::Picture, video::About, worker::Worker,
};

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Status {
    pub order: u32,
    pub about: Option<About>,
    pub frame: u32,
    pub paused: bool,
    pub ended: bool,
    pub error: Option<Error>,
    pub volume: u32,
    pub mute: bool,
    pub elapsed: u64,
    pub gaps: u32,
    pub hw: u32,
    pub sw: u32,
}

struct Shared {
    status: Status,
    seek: Option<u32>,
    output: u32,
    opening: bool,
    due: u64,
    picture: Option<(Image, Option<Vec<u8>>)>,
}
static SHARED: Mutex<Shared> = Mutex::new(Shared {
    status: Status { order: 0, about: None, frame: 0, paused: false, ended: false, error: None, volume: 100, mute: false, elapsed: 0, gaps: 0, hw: 0, sw: 0 },
    seek: None,
    output: 0,
    opening: false,
    due: 0,
    picture: None,
});

struct Frame {
    scene: (u32, u32),
    at: u32,
    size: u32,
    start: usize,
    data: Vec<u8>,
}

// RGB565 из VIDEO_READ уже лежит за отсчётами. Оставляем его там до вывода
// вместо копирования кадра между двумя большими участками PSRAM.
pub struct Image {
    pub width: i32,
    pub height: i32,
    data: Vec<u8>,
    start: usize,
    pub blocked: bool,
    pub tiled: usize, // число байт команд вместо линейного RGB565
}
impl Image {
    pub fn stride(&self) -> usize {
        (self.width as usize * 2).next_multiple_of(4)
    }
    pub fn tiles(&self) -> &[u8] {
        &self.data[..self.tiled]
    }
    pub fn unpack(&mut self) -> Result {
        if self.blocked {
            let stride = self.stride();
            let mut raw = os::codec::room::<u8>(stride * self.height as usize)?;
            crate::tiles::expand4(self.tiles(), &mut raw, stride);
            self.data = raw;
            self.blocked = false;
            self.tiled = 0;
        }
        if self.tiled != 0 {
            if !crate::tiles::unpack(&mut self.data, self.tiled, self.width as usize, self.height as usize) {
                return Err(Error::BAD_VALUE);
            }
            self.start = 0;
            self.tiled = 0;
        }
        Ok(())
    }
    pub fn pixels(&self) -> &[u8] {
        debug_assert_eq!(self.tiled, 0);
        &self.data[self.start..][..self.stride() * self.height as usize]
    }
}
impl From<Picture> for Image {
    fn from(p: Picture) -> Image {
        Image { width: p.width, height: p.height, data: p.pixels, start: 0, blocked: false, tiled: 0 }
    }
}
struct Drawn {
    scene: (u32, u32),
    at: u32,
    picture: Result<Image>,
    hardware: bool,
    compressed: Option<Vec<u8>>,
    elapsed: u64,
}

// Не держим часы показа на вызове VIDEO_READ. Выдавшие запросы и полученные
// пакеты помечены номером фильма и перемотки, как и результаты декодера JPEG.
struct Read {
    scene: (u32, u32),
    at: u32,
    only: bool,
    bytes: Vec<u8>,
}
struct Packet {
    read: Read,
    result: Result<(usize, usize, u32)>,
    elapsed: u64,
}
// Ответ может оставаться в Worker после ошибки декодера или закрытия.
// Только выполняющийся запрос должен удерживать открытый фильм и буфер диска.
static READ: Worker<(Arc<crate::input::Input>, Read), Packet> = Worker::new();
static SPARE: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
const MAX_PIXELS: usize = (JPEG_HW_WIDTH * JPEG_HW_HEIGHT * 2) as usize;
static TILE_ROOM: AtomicUsize = AtomicUsize::new(MAX_PIXELS);

pub fn recycle(picture: Image) {
    let mut pool = SPARE.lock();
    if pool.len() < 3 && picture.data.len() >= 64 * 1024 {
        pool.push(picture.data);
    }
}

fn reuse(n: usize) -> Option<Vec<u8>> {
    let mut pool = SPARE.lock();
    let i = pool.iter().position(|v| v.capacity() >= n)?;
    Some(pool.swap_remove(i))
}

static PLAY: Worker<(u32, String, bool), ()> = Worker::new();
static DRAW: Worker<(Frame, Option<Arc<Service>>, bool), Drawn> = Worker::new();
// DRAIN ждёт окончания звука. В это время нужно продолжать показ и принимать перемотку.
static DRAIN: Worker<(Arc<Service>, u32), ()> = Worker::new();

fn jpeg(hw: &Service, bytes: &[u8], mode: u32) -> Result<Image> {
    // Учитываем геометрию предыдущего ответа, а не степень его сжатия.
    // Следующий кадр того же размера может состоять целиком из полных плиток.
    let size = if mode == 4 { MAX_PIXELS / 4 } else if mode == 3 { TILE_ROOM.load(Ordering::Relaxed) } else { MAX_PIXELS };
    let mut pixels = if let Some(mut buf) = reuse(size) {
        buf.resize(size, 0);
        buf
    } else {
        os::codec::room::<u8>(size)?
    };
    let decode = |pixels: &mut [u8]| hw.call(Call::new(JPEG_HW_DECODE).args([mode, 0, 0, 0]).send(bytes).receive(pixels));
    let reply = match decode(&mut pixels) {
        Err(Error::TOO_BIG) if size < MAX_PIXELS => {
            pixels.try_reserve_exact(MAX_PIXELS - size).map_err(|_| Error::NO_MEMORY)?;
            pixels.resize(MAX_PIXELS, 0);
            decode(&mut pixels)?
        }
        // При срыве DMA драйвер освобождает декодер. Один повтор в том же
        // буфере, прежде чем запускать медленный программный разбор.
        Err(Error::BAD_VALUE | Error::BUSY | Error::NO_MEMORY) => decode(&mut pixels)?,
        result => result?,
    };
    let [width, height, w, h] = reply.ret;
    let half = mode == 2 && w >= 448 && w <= JPEG_HW_WIDTH && h <= JPEG_HW_HEIGHT && w % 16 == 0 && h % 2 == 0
        && (width, height) == (w / 2, h / 2);
    let blocked = mode == 4 && (w,h) == (0,4);
    let tiled = mode == 3 && (w, h) == (0, 3) && height % 8 == 0;
    if !(1..=JPEG_HW_WIDTH).contains(&width) || !(1..=JPEG_HW_HEIGHT).contains(&height) || (!half && width % 16 != 0)
        || if blocked { height % 4 != 0 || reply.size != (width * height / 2) as usize } else if tiled {
            let count = (width * height / 128) as usize;
            260 * count > pixels.len() || reply.size % 4 != 0 || !(4 * count..=260 * count).contains(&reply.size)
        } else { reply.size != (width * height * 2) as usize } {
        return Err(Error::BAD_VALUE);
    }
    if mode == 3 {
        // Драйвер может вернуть линейный RGB565 даже на запрос плиток.
        // Размер ответа уже проверен. При смене разрешения есть повтор TOO_BIG.
        let next = if tiled { (width * height / 128 * 260) as usize } else { reply.size };
        TILE_ROOM.store(next, Ordering::Relaxed);
    }
    let (width, height) = (width as i32, height as i32);
    Ok(Image { width, height, data: pixels, start: 0, blocked, tiled: if tiled || blocked { reply.size } else { 0 } })
}

pub fn detail(data: &[u8]) -> Result<Image> {
    jpeg(&Service::open("jpeg.hw")?, data, 0)
}

pub static BLOCKS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub static COMPACT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn start() -> Result {
    READ.start(|(movie, mut read), tell| {
        let start = os::clock_us();
        let result = movie.packet(read.at, &mut read.bytes, read.only);
        tell(Packet { read, result, elapsed: os::clock_us() - start });
    })?;
    DRAIN.start(|(audio, number), _| {
        let _ = audio.call(Call::new(AUDIO_DRAIN).args([number, 0, 0, 0]));
    })?;
    DRAW.start(|(frame, hw, compact), tell| {
        let start = os::clock_us();
        let use_blocks = !compact && BLOCKS.load(Ordering::Relaxed);
        let fast = hw.and_then(|service| jpeg(&service, &frame.data, if compact { 2 } else if use_blocks { 4 } else { 3 }).ok());
        let hardware = fast.is_some();
        let keep = fast.as_ref().is_some_and(|im| compact || im.blocked);
        let picture = fast.map_or_else(|| {
            Picture::from_data(&frame.data, 640, 480, false, 0)
                .and_then(|picture| if picture.torn { Err(Error::BAD_VALUE) } else { Ok(Image::from(picture)) })
        }, Ok);
        tell(Drawn { scene: frame.scene, at: frame.at, picture, hardware, compressed: keep.then_some(frame.data), elapsed: os::clock_us() - start });
    })?;
    PLAY.start(|(order, path, measuring), _| {
        if SHARED.lock().status.order != order {
            return;
        }
        if let Err(why) = play(order, &path, measuring) {
            SPARE.lock().clear();
            drop(READ.take());
            drop(DRAW.take());
            if let Ok(mem) = os::memory() {
                os::info!("VIDEO_ERROR code={} free_kib={}", why.code(), mem.pages_free * (mem.page_size / 1024));
            }
            let mut shared = SHARED.lock();
            if shared.status.order == order {
                shared.picture = None;
                shared.opening = false;
                shared.status.error = Some(why);
            }
        }
    })
}

pub fn open(path: &str, measuring: bool) {
    SPARE.lock().clear();
    TILE_ROOM.store(MAX_PIXELS, Ordering::Relaxed);
    let order = {
        let mut shared = SHARED.lock();
        let Status { order, volume, mute, .. } = shared.status;
        shared.status = Status { order: order.wrapping_add(1), volume, mute, ..Status::default() };
        shared.seek = None;
        shared.opening = false;
        shared.picture = None;
        shared.status.order
    };
    if !path.is_empty() {
        PLAY.give((order, path.into(), measuring));
    }
}
pub fn status() -> Status {
    SHARED.lock().status
}

pub fn presented(order: u32) {
    let mut shared = SHARED.lock();
    if shared.status.order == order {
        shared.opening = false;
    }
}

pub fn take() -> (Status, Option<(Image, Option<Vec<u8>>)>) {
    PLAY.take();
    let mut shared = SHARED.lock();
    let ready = shared.opening || !shared.status.paused && shared.due <= os::clock_us();
    (shared.status, if ready { shared.picture.take() } else { None })
}

pub fn volume(level: u32, mute: bool) {
    let mut shared = SHARED.lock();
    shared.status.volume = level.min(100);
    shared.status.mute = mute;
}
pub fn output(number: u32, unmute: bool) {
    let mut shared = SHARED.lock();
    shared.output = number;
    if unmute {
        shared.status.mute = false;
        if shared.status.volume == 0 { shared.status.volume = 5 }
    }
}
pub fn toggle() {
    let mut shared = SHARED.lock();
    if shared.status.ended {
        shared.seek = Some(0);
        shared.status.ended = false;
        shared.status.paused = false;
    } else {
        shared.status.paused = !shared.status.paused;
    }
}
/// Вернуть прежнюю паузу после закрытия списка. На последнем кадре это не перезапуск.
pub fn pause(paused: bool) {
    SHARED.lock().status.paused = paused;
}
pub fn seek(at: u32) {
    let mut shared = SHARED.lock();
    if let Some(about) = shared.status.about {
        shared.seek = Some(at.min(about.frames - 1));
        shared.picture = None;
        shared.status.ended = false;
    }
}

struct Sound {
    audio: Arc<Service>,
    number: u32,
    capacity: u32,
}
impl Sound {
    fn open(rate: u32, name: &str) -> Result<Self> {
        let audio = Service::open("audio")?;
        let title = &name[..name.floor_char_boundary(AUDIO_TITLE_SIZE as usize - 1)];
        let [number, capacity, ..] = audio.call(Call::new(AUDIO_OPEN).args([rate, AUDIO_F32, 1400, 0]).send(title.as_bytes()))?.ret;
        Ok(Self { audio: Arc::new(audio), number, capacity })
    }
    fn ask(&self, code: u32, arg: u32) -> Result<[u32; 4]> {
        self.audio.call(Call::new(code).args([self.number, arg, 0, 0])).map(|answer| answer.ret)
    }
    fn write(&self, bytes: &[u8]) -> Result<usize> {
        let call = Call::new(AUDIO_WRITE).args([self.number, AUDIO_NOW, 0, 0]).send(bytes);
        Ok(self.audio.call(call)?.ret[0] as usize * 8)
    }
}
impl Drop for Sound {
    fn drop(&mut self) {
        let _ = self.ask(AUDIO_CLOSE, 0);
    }
}

fn play(order: u32, path: &str, measuring: bool) -> Result {
    let movie = Arc::new(crate::input::Input::open(path)?);
    let about = movie.about();
    let direct = !matches!(&*movie, crate::input::Input::General(_));
    let avi = matches!(&*movie, crate::input::Input::Avi(_));
    // У локального AVI размер картинки уже проверяется по VIDEO_PACKET
    // перед чтением, Vec увеличивается только для действительно крупных кадров.
    let input_bytes = if avi { AUDIO_WRITE_LIMIT } else { VIDEO_PACKET } as usize;
    let sound = if about.rate != 0 { Some(Sound::open(about.rate, path.rsplit('/').next().unwrap_or(""))?) } else { None };
    let mut buffer = os::codec::room::<u8>(AUDIO_WRITE_LIMIT as usize)?;
    let mut io = Some(os::codec::room::<u8>(input_bytes)?);
    let (mut fetch_us, mut decode_us, mut fetch_max, mut decode_max) = (0u64, 0u64, 0u64, 0u64);
    {
        let mut shared = SHARED.lock();
        if shared.status.order != order {
            return Ok(());
        }
        shared.status.about = Some(about);
        shared.seek = Some(0);
    }
    let units = if sound.is_some() { about.rate } else { 1_000_000 };
    let mut pending = VecDeque::<Frame>::new();
    let mut ready = VecDeque::<(u32, Image, Option<Vec<u8>>)>::new();
    let compact = COMPACT.load(core::sync::atomic::Ordering::Relaxed);
    // Одна связь на ролик. У TGV и V31 своя картинка, драйвер им не нужен.
    let mut decoder = None;
    let (mut hw, mut sw) = (0, 0);
    let (mut scene, mut level) = (0u32, u32::MAX);
    let (mut first, mut now, mut next) = (0, 0, 0);
    let (mut sent, mut bytes) = (0, 0);
    let (mut base, mut mark) = (0, os::clock_us());
    let (mut preview, mut held, mut last_drawn) = (true, false, false);
    let (mut priming, mut draining) = (false, false);
    let (mut written, mut gaps, mut started) = (0u64, 0, 0);
    let goal = sound.as_ref().map_or(0, |s| u64::from(s.capacity.min(about.rate * 13 / 10)));
    let mut budget = 0;
    let mut ahead = u32::MAX;
    let mut refill = false;
    let (mut last_offer, mut waits, mut restart) = (0u64, 0u32, 0u64);
    let mut signal = crate::signal::Signal::default();
    let mut limit = if avi { 1024 * 1024 } else { 4 * 1024 * 1024 };
    let mut routed = 0;
    let mut timing = crate::timing::Timing::default();
    let period = about.units(1, 1_000_000);
    loop {
        let (status, jump, available, output, opening) = {
            let mut shared = SHARED.lock();
            if shared.status.order != order {
                return Ok(());
            }
            (shared.status, shared.seek.take(), shared.picture.is_none(), shared.output, shared.opening)
        };
        if let Some(frame) = jump {
            if io.is_none() && !READ.busy() {
                io = Some(os::codec::room::<u8>(input_bytes)?);
            }
            timing = crate::timing::Timing::default();
            scene = scene.wrapping_add(1);
            last_drawn = false;
            pending.clear();
            ready.clear();
            (first, now, next, sent, bytes) = (frame, frame, frame, 0, 0);
            (preview, held, base) = (true, true, about.units(frame, units));
            (priming, draining, written, started) = (sound.is_some(), false, 0, 0);
            (budget, ahead) = (0, u32::MAX);
            refill = false;
            (last_offer, waits, restart) = (0, 0, 0);
            signal = crate::signal::Signal::default();
            if let Some(sound) = &sound {
                sound.ask(AUDIO_PAUSE, 1)?;
                sound.ask(AUDIO_FLUSH, 0)?;
            }
        }
        // Сначала перевести наш поток, затем снимать тишину. Не менять выход всей ОС.
        if output != routed && let Some(sound) = &sound {
            // Устройство могло исчезнуть между выбором и AUDIO_DIRECT.
            // Служба пришлёт событие, список и номер будут обновлены.
            if sound.ask(AUDIO_DIRECT, output).is_err() {
                let _ = sound.ask(AUDIO_DIRECT, 0);
            }
            routed = output;
        }
        let target = if status.mute { 0 } else { status.volume };
        if target != level {
            level = target;
            if let Some(sound) = &sound {
                sound.ask(AUDIO_LEVEL, level)?;
            }
        }
        // Пока поток на паузе, служба audio не начнёт играть по таймеру через 20 мс.
        // Для короткого ролика или крупных кадров достаточно того, что помещается.
        let queued_bytes = pending.iter().map(|f| f.data.len()).sum::<usize>();
        let room = pending.len() < 48 && queued_bytes < limit;
        if written >= goal || !room || next == about.frames && sent == bytes {
            priming = false;
        }
        if restart != 0 && (written >= restart || !room || next == about.frames && sent == bytes) {
            restart = 0;
            refill = false;
            ahead = u32::MAX;
        }
        // Создание окна, первый полный рисунок и заполнение SDRAM могут длиться
        // дольше чтения аудиозапаса. Часы идут только после первого вывода.
        let stop = preview || opening || priming || status.paused || status.ended || restart != 0
            || started == 0 && !movie.buffered();
        let time = os::clock_us();
        if stop != held {
            if let Some(sound) = &sound {
                sound.ask(AUDIO_PAUSE, u32::from(stop))?;
            } else if stop {
                base += time - mark;
            } else {
                mark = time;
            }
            timing = crate::timing::Timing::default();
            held = stop;
            if !held && started == 0 {
                started = os::clock_us();
            }
        }
        let mut position = 0;
        if !held {
            position = if let Some(sound) = &sound {
                let [low, high, queued, missed] = sound.ask(AUDIO_STATE, 0)?;
                gaps = missed;
                let played = (u64::from(high) << 32) | u64::from(low);
                ahead = queued.max((written.saturating_sub(played) * 1000 / u64::from(units)) as u32);
                // Экран и карта /tang делят LINK. Если запас падает, сразу прекращаем
                // отдавать экрану даже готовые кадры, пока не подкачаем звук.
                // При прямом чтении V31 каждый кадр всё равно нужен для
                // восстановления следующего. Разбираем готовую очередь до
                // реальной остановки часов, без искусственной паузы на 265 мс.
                let low = next < about.frames && room;
                refill = !direct && low && ahead < if refill { 500 } else { 235 };
                // Если носитель медленнее фильма, держим общее время, пока читаем
                // запас. Время и число таких остановок учитываются в замере.
                if low && ahead < 140 && goal > u64::from(units / 2) {
                    restart = played + goal;
                    waits += 1;
                }
                about.sample(first) + played
            } else {
                base + (time - mark)
            };
            while now < about.frames && position >= about.units(now + 1, units) {
                now += 1;
            }
        }

        for drawn in DRAW.take() {
            if drawn.scene == (order, scene) {
                ready.push_back((drawn.at, drawn.picture?, drawn.compressed));
                decode_us += drawn.elapsed;
                decode_max = decode_max.max(drawn.elapsed);
                if drawn.hardware { hw += 1 } else { sw += 1 }
            }
        }
        let mut show = None;
        let mut due = 0;
        let first_view = preview;
        // Если чтение ненадолго задержалось, успеваем показать отставший кадр
        // до следующего. Не перезаписываем картинку, пока её не забрало окно.
        // Три готовых кадра плюс один в окне. При короткой задержке LINK
        // разбираем эту очередь, пока её можно догнать на частоте монитора.
        let late = now.saturating_sub(4);
        // Отдать в окно один кадр заранее. Пока поток чтения занят звуком
        // или новым пакетом, окно само начнёт отправку в нужный момент.
        if available && !refill && (preview || !held && time.saturating_sub(last_offer) >= 12_000)
            && ready.front().is_some_and(|(at, ..)| *at <= now.saturating_add(u32::from(!held))) {
            while ready.get(1).is_some_and(|(at, ..)| *at <= late) {
                if let Some((_, image, _)) = ready.pop_front() { recycle(image) }
            }
            show = ready.pop_front().map(|(at, picture, original)| {
                last_drawn = at + 1 == about.frames;
                if !preview {
                    let wait = about.units(at, units).saturating_sub(position) * 1_000_000 / u64::from(units);
                    // Пока запрос к AUDIO_STATE был в пути, звук шёл дальше.
                    let stamp = time + (os::clock_us() - time).min(6_000) / 2;
                    let lead = if picture.tiled != 0 { 24_000 } else if picture.width >= 400 { 15_000 } else { 5_000 };
                    due = timing.start(at, period, stamp + wait, lead);
                }
                (picture, original)
            });
            last_offer = time;
            preview = false;
        }
        if !refill && !DRAW.busy() && ready.len() < if avi { 2 } else if compact { 5 } else { 3 } {
            while pending.get(1).is_some_and(|second| second.at <= late) {
                pending.pop_front();
            }
            if let Some(frame) = pending.pop_front() {
                if frame.size == 0 {
                    let service = decoder.get_or_insert_with(|| Service::open("jpeg.hw").ok().map(Arc::new));
                    DRAW.give((frame, service.clone(), compact && !status.paused));
                } else {
                    // V31 и TGV уже дали точки. Не будим ещё один поток ради перекладывания указателя.
                    let (width, height) = ((frame.size & 65535) as i32, (frame.size >> 16) as i32);
                    ready.push_back((frame.at, Image { width, height, data: frame.data, start: frame.start, blocked: false, tiled: 0 }, None));
                }
            }
        }
        {
            let mut shared = SHARED.lock();
            if shared.status.order == order && shared.seek.is_none() {
                shared.status.frame = now;
                shared.status.ended = now == about.frames && last_drawn && shared.picture.is_none() && show.is_none();
                if shared.status.ended && !status.ended {
                    shared.status.elapsed = os::clock_us().saturating_sub(started);
                    shared.status.gaps = gaps;
                    shared.status.hw = hw;
                    shared.status.sw = sw;
                    if measuring {
                        os::info!("VIDEO_WORK read={fetch_us} decode={decode_us} slowread={fetch_max} slowdecode={decode_max} waits={waits}");
                    }
                    if measuring && sound.is_some() {
                        os::info!("VIDEO_SOUND samples={} bursts={} quiet={} cycles={} rate={}",
                                  written, signal.bursts, signal.longest, signal.cycles, about.rate);
                    }
                }
                if show.is_some() {
                    shared.opening = first_view;
                    shared.due = due;
                    shared.picture = show;
                }
            }
        }

        // Звук и сжатые картинки берём немного вперёд. У медленного экрана не растёт очередь полных кадров.
        if sent < bytes && let Some(sound) = &sound {
            let count = sound.write(&buffer[sent..bytes])?;
            if measuring {
                signal.add(&buffer[sent..sent + count], about.rate);
            }
            sent += count;
            written += (count / 8) as u64;
        }
        if !draining && next == about.frames && sent == bytes && let Some(sound) = &sound {
            DRAIN.take();
            DRAIN.give((sound.audio.clone(), sound.number));
            draining = true;
        }
        if sent == bytes {
            for mut packet in READ.take() {
                if packet.read.scene == (order, scene) {
                    let (audio, len, size) = packet.result?;
                    fetch_us += packet.elapsed;
                    fetch_max = fetch_max.max(packet.elapsed);
                    buffer.get_mut(..audio).ok_or(Error::TOO_BIG)?.copy_from_slice(&packet.read.bytes[..audio]);
                    (sent, bytes) = (0, audio);
                    if !packet.read.only {
                        let (start, data) = if size != 0 {
                            let stride = ((size & 65535) as usize * 2).next_multiple_of(4);
                            if stride.checked_mul((size >> 16) as usize) != Some(len) { return Err(Error::BAD_VALUE) }
                            // На границе кадров у звука может быть ещё одна стереопара.
                            let cap = (audio + len + 8).next_multiple_of(32).min(VIDEO_PACKET as usize);
                            let input = match reuse(cap) {
                                Some(mut input) => { input.resize(cap, 0); input }
                                None if next + 1 == about.frames => Vec::new(),
                                None => match os::codec::room::<u8>(cap) {
                                    Ok(input) => input,
                                    Err(Error::NO_MEMORY) if pending.len() >= 2 => {
                                        // Звук уже в buffer. При тесноте пропускаем одну
                                        // картинку, уменьшаем очередь и используем этот же
                                        // пакет для следующего чтения.
                                        limit = queued_bytes.saturating_sub(cap).max(cap);
                                        io = Some(packet.read.bytes);
                                        next += 1;
                                        continue;
                                    }
                                    Err(why) => return Err(why),
                                },
                            };
                            (audio, core::mem::replace(&mut packet.read.bytes, input))
                        } else {
                            let mut data = Vec::new();
                            data.try_reserve_exact(len).map_err(|_| Error::NO_MEMORY)?;
                            data.extend_from_slice(&packet.read.bytes[audio..audio + len]);
                            (0, data)
                        };
                        pending.push_back(Frame { scene: (order, scene), at: next, size, start, data });
                    }
                    next += 1;
                    io = if packet.read.bytes.is_empty() { None } else { Some(packet.read.bytes) };
                } else if io.is_none() {
                    io = Some(os::codec::room::<u8>(input_bytes)?);
                }
            }
        }
        if next < about.frames && (preview || priming || !held || restart != 0) && room && !READ.busy()
            && let Some(data) = io.take_if(|_| sound.is_some() || next.saturating_sub(now) < 4)
        {
            // Если запас тает, уменьшаем работу экрана, не теряя ни одного отсчёта.
            // Не пропускаем первый кадр после перемотки и последний кадр фильма.
            let every = if ahead < 150 { 4 } else if ahead < 235 { 2 } else { 1 };
            budget = (budget + 1) % every;
            let only = !direct && sound.is_some() && !priming && !preview && restart == 0 && budget != 0 && next + 1 < about.frames;
            READ.give((movie.clone(), Read { scene: (order, scene), at: next, only, bytes: data }));
            continue;
        }
        os::sleep(Duration::from_millis(if held && !preview && !priming && restart == 0 { 24 } else { 1 }));
    }
}
