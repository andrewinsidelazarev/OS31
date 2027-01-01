//! Новое ядро ОС для Tang: принять, записать, попробовать.
//!
//! Ядро присылает служба обновлений — кусками, вызовом `SCREEN_CORE`. Пока оно не пришло целиком и не проверено, экран работает как обычно.
//! Дальше всё делает поток [`crate::keep`], хозяин Tang: переводит её в TS-Config (только у неё есть мост к flash), читает прежнее ядро в
//! память, пишет новое и запускает его. Экран ОС на это время гаснет, на мониторе — строки Evo.
//!
//! Новое ядро может и не заработать. Тогда BL616 через три секунды сам вернёт Tang в TS-Config, а мы запишем обратно прежнее ядро.
//! Прошлое лежит в памяти, пока новое не показало экран.
//!
//! То ли ядро в слоте, что пришло с этой версией ОС, решает служба обновлений: файл лежит у неё. Мы даём ей образцы слота ([`look`]).
use crate::{
    SHARED,
    flash::{BLOCK, ROOM, begins, is_os_core},
    link::{Done, Link, Timer, nap},
    monitor_to_tang, ready, tell,
};
use os::{Error, Request, Result, abi::*, alloc::format, alloc::vec, alloc::vec::Vec, evo::Evo, info, warn};

/// Столько ждём TS-Config после ухода из ядра ОС, мс.
const PATIENCE: u64 = 10_000;
/// Столько читаем из слота, не отпуская линию.
const STEP: usize = 0x4000;

/// Что прислали.
pub struct Parcel {
    image: Vec<u8>,
    /// Пришло всё: кому ответить, когда дело кончится.
    order: Option<Request>,
    /// Прошлое дело ещё не кончено.
    busy: bool,
}
impl Parcel {
    pub const fn new() -> Parcel {
        Parcel { image: Vec::new(), order: None, busy: false }
    }
    /// Ядро пришло целиком и ждёт записи.
    pub fn came(&self) -> bool {
        self.order.is_some()
    }
    /// Очередной кусок. `true` — это последний, и ядро годное.
    fn add(&mut self, [place, last, ..]: [u32; 4], data: &[u8], size: usize) -> Result<bool> {
        if self.busy {
            return Err(Error::BUSY);
        }
        if place == 0 {
            self.image = Vec::new(); // начали заново
        }
        if place as usize != self.image.len() || size != data.len() {
            return Err(Error::BAD_VALUE);
        }
        if self.image.len() + data.len() > ROOM {
            self.image = Vec::new();
            return Err(Error::TOO_BIG);
        }
        self.image.try_reserve(data.len()).map_err(|_| Error::NO_MEMORY)?;
        self.image.extend_from_slice(data);
        if last != 0 && !is_os_core(&self.image) {
            self.image = Vec::new();
            return Err(Error::BAD_VALUE);
        }
        Ok(last != 0)
    }
}
/// Вызов `SCREEN_CORE`. На последний кусок ответ придёт, когда новое ядро заработает.
pub fn receive(request: Request, data: &[u8]) {
    if !request.has_right("screen.core") {
        let _ = request.refuse(Error::DENIED);
        return;
    }
    let mut parcel = SHARED.parcel.lock();
    let _ = match parcel.add(request.arg(), data, request.in_size()) {
        Ok(true) => {
            (parcel.busy, parcel.order) = (true, Some(request));
            SHARED.news.ring();
            Ok(())
        }
        Ok(false) => request.reply(0, [0; 4], &[]),
        Err(why) => request.refuse(why),
    };
}

/// Посмотреть, что лежит в слоте. Мост к flash есть только в TS-Config, поэтому смотрим до того, как запустить ядро ОС, и помним. Не вышло —
/// образцов нет, и о ядре служба обновлений ничего не скажет: лучше промолчать, чем назвать чужим своё.
pub fn look(link: &Link) {
    let samples = link.samples();
    if let Err(why) = &samples {
        warn!("slot 4 of Tang is not read: {why}");
    }
    *SHARED.slot.lock() = samples.ok();
}
/// Вызов `SCREEN_SLOT`.
pub fn samples(request: Request) {
    let samples = *SHARED.slot.lock();
    let _ = match samples {
        Some(samples) => request.reply(0, [0; 4], &samples.map(u32::to_le_bytes).concat()),
        None => request.refuse(Error::NOT_FOUND),
    };
}

/// Чем кончилось.
enum End {
    /// Ядро записано и показало экран.
    Works,
    /// Записано, но экран сейчас не нужен: на Evo не ОС. Попробуем, когда она выйдет на связь.
    Untried,
    Failed(Error, u32),
}
/// Ответить тому, кто прислал ядро. Ему уже ответили — ничего.
fn finish(request: Option<Request>, end: End) {
    let Some(request) = request else { return };
    let mut parcel = SHARED.parcel.lock();
    (parcel.busy, parcel.image) = (false, Vec::new());
    let _ = match end {
        End::Works => request.reply(0, [0; 4], &[]),
        End::Untried => request.reply(0, [SCREEN_CORE_UNTRIED, 0, 0, 0], &[]),
        End::Failed(why, reason) => request.refuse_with(why, [reason, 0, 0, 0], &[]),
    };
}

/// Новое ядро записано, но экрана ещё не показало.
pub struct Trial {
    /// Что лежало в слоте раньше; пусто — ядра там не было.
    old: Vec<u8>,
    request: Option<Request>,
    began: Timer,
}
impl Trial {
    /// Новое ядро показало экран.
    pub fn works(self) {
        info!("the new OS core works");
        finish(self.request, End::Works);
    }
    /// Проверить его сейчас не на чем: на Evo не ОС. Ждать с ответом незачем, а прежнее ядро ещё пригодится.
    pub fn later(&mut self) {
        if let Some(request) = self.request.take() {
            info!("the new OS core is written; it starts together with the OS on Evo");
            finish(Some(request), End::Untried);
        }
    }
    /// Tang пропала и не возвращается.
    pub fn lost(&mut self) {
        if self.began.passed(60_000)
            && let Some(request) = self.request.take()
        {
            finish(Some(request), End::Failed(Error::IO, SCREEN_CORE_SILENT));
        }
    }
    /// Новое ядро не заработало: вернуть прежнее.
    pub fn back(self) {
        warn!("the new OS core does not work");
        let restored = !self.old.is_empty() && to_config().and_then(|()| write(&self.old)).is_ok();
        info!("{}", if restored { "the previous OS core is back" } else { "the previous OS core is not restored" });
        finish(self.request, End::Failed(Error::IO, if restored { SCREEN_CORE_RETURNED } else { SCREEN_CORE_SILENT }));
    }
}

/// Дождаться в Tang ядра TS-Config: из ядра ОС она уходит туда по просьбе, а грузится сама.
fn to_config() -> Done {
    SHARED.link.lock().leave();
    let timer = Timer::start();
    loop {
        {
            let link = &mut *SHARED.link.lock();
            if link.find().is_ok() && link.runs(TANG_CORE_TS) {
                return Ok(());
            }
        }
        if timer.passed(PATIENCE) {
            return Err("Tang does not return to TS-Config");
        }
        nap(200);
    }
}
/// Что лежит в слоте, без пустого хвоста. Не ядро ОС — пусто.
fn old() -> Done<Vec<u8>> {
    let mut slot = vec![0xFF; ROOM];
    for from in (0..ROOM).step_by(STEP) {
        SHARED.link.lock().slot(from, &mut slot[from..from + STEP])?;
        if !begins(&slot) {
            break; // слот пуст или в нём что-то другое
        }
        // Конец ядра узнаётся по его метке. За ней ещё десяток байтов, поэтому кончаем не сразу, а кусок спустя.
        if is_os_core(&slot[..from]) {
            slot.truncate(from + STEP);
            return Ok(slot);
        }
    }
    if is_os_core(&slot) { Ok(slot) } else { Ok(Vec::new()) }
}
/// Записать ядро в слот. Линию между блоками отпускаем: она нужна не только нам.
fn write(image: &[u8]) -> Done {
    let blocks = image.len().div_ceil(BLOCK);
    let mut told = 0;
    for block in 0..blocks {
        let part = block * 4 / blocks * 25;
        if part != told {
            told = part;
            tell(SCREEN_SEARCHING, &format!("writing the OS core to Tang: {part} %"));
        }
        SHARED.link.lock().store(image, block)?;
    }
    SHARED.link.lock().crown(image)
}

/// Пришло новое ядро — записать его. Вернулось `Some` — ядро в слоте ещё не пробовали. `last` — то же о прошлом.
pub fn take(evo: &Evo, session: u32, last: Option<Trial>) -> Option<Trial> {
    let (request, image) = {
        let mut parcel = SHARED.parcel.lock();
        let Some(request) = parcel.order.take() else { return last };
        (request, core::mem::take(&mut parcel.image))
    };
    if ready() {
        monitor_to_tang(evo, false, session); // сначала монитор — Evo: ей сейчас показывать строки
    }
    tell(SCREEN_SEARCHING, "a new OS core for Tang"); // с этой минуты экрана нет, и к Tang никто больше не обращается
    let old = match to_config().and_then(|()| old()) {
        Ok(old) => old,
        Err(why) => {
            warn!("the OS core is not written: {why}");
            finish(Some(request), End::Failed(Error::ABSENT, 0));
            return last;
        }
    };
    if old.starts_with(&image) {
        info!("this OS core is already in Tang");
        look(&SHARED.link.lock());
        finish(Some(request), if last.is_some() { End::Untried } else { End::Works });
        return last;
    }
    info!("writing the OS core to slot 4 of Tang, {} KB", image.len() / 1024);
    if let Err(why) = write(&image) {
        warn!("the OS core is not written: {why}");
        let restored = !old.is_empty() && write(&old).is_ok();
        info!("{}", if restored { "the previous OS core is back" } else { "there is no OS core in slot 4 now" });
        finish(Some(request), End::Failed(Error::IO, SCREEN_CORE_FLASH));
        return last;
    }
    look(&SHARED.link.lock());
    // Прошлое ядро тоже ещё не пробовали — возвращать, если что, надо не его, а то, что было до него.
    Some(Trial { old: last.map_or(old, |last| last.old), request: Some(request), began: Timer::start() })
}
