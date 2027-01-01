//! OS.SPG на том конце канала: сеанс и приказы. Кадры описаны в evo/PROTOCOL.md.
//!
//! Приказ — кадр и один ответ на него; приказы идут строго по одному. Кадр может потеряться, поэтому приказ, на который не ответили,
//! посылается снова с тем же номером: чтение и запись Evo исполнит ещё раз (это безвредно), а на остальное вернёт прежний ответ.
//!
//! Диск IDE после включения раскручивается до 40 секунд, и всё это время Evo молчит, поэтому приказы дискам ждут долго, прочие —
//! недолго. Сброс Evo прерывает ожидание сразу: она поздоровается заново.
use crate::ram_map::{COUNT, FIRST, PAGE};
use alloc::vec::Vec;
use core::{fmt, mem};
use os::{Level, Mutex, abi::*};

const PROTOCOL: u8 = 1;
// Кадры Evo.
const HELLO: u8 = 0x47;
const ALIVE: u8 = 0x48;
const PULL: u8 = 0x49;
const INPUT: u8 = 0x4A;
const SECTORS: u8 = 0x4B;
const DONE: u8 = 0x4C;
// Ответы ESP.
const HELLO_ANSWER: u8 = 0xC7;
const ALIVE_ANSWER: u8 = 0xC8;
const PULL_ANSWER: u8 = 0xC9;

/// Через сколько миллисекунд повторить приказ и сколько ждать ответа всего.
const REPEAT: u32 = 2000;
const PATIENCE: u32 = 7000;
const DISK_PATIENCE: u32 = 45000;
const SECTOR: usize = EVO_SECTOR as usize;
const DMA: u8 = 1;
const RAM_CLOSED: u8 = 2;
const RAM_TAG: u32 = 0xA700_0000;
const _: () = assert!(PAGE == 16 * 1024 && SECTOR == 512 && FIRST + COUNT <= 256);

fn ram_order(page: u8) -> [u8; 6] {
    disk_order(0xFE, RAM_TAG | u32::from(page), (PAGE / SECTOR) as u32)
}


/// Всё, что вокруг: время, канал и те, кому интересен Evo. В ОС это сама служба, на ПК — стенд.
pub trait World {
    fn millis(&self) -> u32;
    /// Кадр для Evo; `false` — очередь полна.
    fn send(&self, code: u8, data: &[u8]) -> bool;
    /// `[джойстик][кнопки мыши][X][Y][байты PS/2…]`.
    fn input(&self, data: &[u8]);
    /// Сеанс начался или кончился (номер 0).
    fn session(&self, number: u32, boot_device: u8);
    /// Поток обмена: «есть ответ».
    fn ring(&self);
    /// Поток приказов: ждать звонка, но не дольше десятой доли секунды. Звонок, который был до этого, не теряется.
    fn wait(&self);
    fn print(&self, level: Level, text: fmt::Arguments);
}

#[derive(Clone, Copy, Default)]
pub struct Session {
    pub number: u32,
    pub boot_device: u8,
    pub version: u16,
    /// Миллисекунд с его начала.
    pub age: u32,
}

#[derive(Clone, Copy, Default)]
pub struct Stats {
    pub orders: u32,
    pub repeats: u32,
    pub timeouts: u32,
    pub bad_sums: u32,
    pub stale: u32,
}

/// Подтвердить эхо можно только после выдачи страницы в том же приказе.
#[derive(Clone, Copy, PartialEq)]
enum RamPhase {
    New,
    Given,
    Confirmed,
}

/// Чего ждёт приказ от Evo и что для неё держит.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    RamRead { page: u8 },
    RamWrite { page: u8, phase: RamPhase },
    Read {
        sector: u32,
        bytes: usize,
    },
    Write,
    /// Записать и сверить: секторы Evo берёт блоками по просьбе ([`Agent::give`]), а потом присылает то, что прочитала с диска.
    Store {
        sector: u32,
        /// STORE_SD и STORE_NEMO просят всю порцию сразу. Сверяем устройство, адрес и длину до выдачи и после эха.
        batch_device: Option<u8>,
        confirmed: bool,
    },
}
/// Приказ, который ждёт ответа.
struct Pending {
    active: bool,
    result: Option<u8>,
    number: u8,
    kind: Kind,
    /// Ответ, прочитанные секторы с их суммами или секторы для записи.
    data: Vec<u8>,
    /// Когда Evo в последний раз подала знак, что исполняет его.
    moved: u32,
    /// Пока он шёл, OS.SPG спросила «ESP жива?»: ответить ещё раз, когда он кончится ([`Agent::alive`]).
    asked: bool,
}
struct State {
    session: Session,
    sessions: u32,
    ram_status: u8,
    started: u32,
    number: u8,
    pending: Pending,
    stats: Stats,
}

/// Флаг ускорения допустим только у READ на Nemo. Для записи номер всегда обычный.
pub fn disk_device(code: u32, device: u32) -> bool {
    (device < EVO_DEVICES && device != EVO_SERIAL)
        || (code == EVO_READ && matches!(device & !EVO_READ_FAST, EVO_NEMO_MASTER | EVO_NEMO_SLAVE))
}

pub struct Agent<W> {
    pub world: W,
    state: Mutex<State>,
}

impl<W: World> Agent<W> {
    pub fn new(world: W) -> Agent<W> {
        let pending = Pending { active: false, result: None, number: 0, kind: Kind::Plain, data: Vec::new(), moved: 0, asked: false };
        // Номера сеансов начинаются с нынешней миллисекунды, а не с нуля: у службы, запущенной заново, они не совпадут с теми, что выдала прежняя.
        // Иначе служба экрана приняла бы новый сеанс за уже знакомый и осталась ждать.
        let state = State {
            session: Session::default(), sessions: world.millis(), ram_status: EVO_E_SESSION as u8, started: 0, number: 0, pending, stats: Stats::default(),
        };
        Agent { world, state: Mutex::new(state) }
    }
    pub fn session(&self) -> Session {
        let now = self.world.millis();
        let state = self.state.lock();
        Session { age: if state.session.number == 0 { 0 } else { now.wrapping_sub(state.started) }, ..state.session }
    }
    /// Состояние для опроса. Перед отправкой сеанс и разрешение сверяются ещё раз под замком.
    pub fn ram_ready(&self) -> bool {
        let state = self.state.lock();
        state.session.number != 0 && state.ram_status == EVO_OK as u8
    }
    #[allow(dead_code)] // нужны только проверкам
    pub fn stats(&self) -> Stats {
        self.state.lock().stats
    }

    // ---- Кадры Evo: поток обмена ----

    pub fn frame(&self, code: u8, data: &[u8]) {
        match code {
            HELLO => self.hello(data),
            ALIVE => self.alive(),
            PULL => self.pull(data),
            INPUT if data.len() >= 4 && self.session().number != 0 => self.world.input(data),
            SECTORS => self.sectors(data),
            DONE => self.done(data),
            _ => {}
        }
    }

    /// «ESP жива?» Ответ: 0 — работаем; 1 — «ESP тебя не знает»: служба перезапустилась, Evo поздоровается заново.
    ///
    /// Раз в секунду OS.SPG спрашивает это и ждёт ответа; три вопроса подряд без ответа — «ESP пропала»: она здоровается заново, и
    /// приказ, который шёл, обрывается. А OS.SPG до 0.3 включительно, получив приказ записи, ждёт от ESP секторы и всё остальное в это
    /// время выбрасывает — ответ на свой вопрос тоже, если он стоял в очереди за приказом. При долгой записи так пропадало по три
    /// ответа подряд (плата, 27.12.2026: файл с карты SD не копировался на диск Nemo — «Диска нет на месте»). Поэтому на вопрос,
    /// пришедший во время записи, ответов два: сразу и ещё раз за её итогом ([`Agent::done`]) — там OS.SPG его уже разберёт.
    fn alive(&self) {
        let mut state = self.state.lock();
        let unknown = state.session.number == 0;
        if state.pending.active && state.pending.kind == Kind::Write {
            state.pending.asked = true;
        }
        drop(state);
        self.world.send(ALIVE_ANSWER, &[unknown.into()]);
    }

    /// `[версия протокола][версия OS.SPG: 2 байта][загрузочное устройство][возможности]`.
    fn hello(&self, data: &[u8]) {
        let now = self.world.millis();
        let known = match *data {
            [PROTOCOL, high, low, boot_device, caps, ..] => Some((u16::from_be_bytes([high, low]), boot_device, caps)),
            _ => None,
        };
        let mut state = self.state.lock();
        if state.pending.active {
            self.finish(&mut state.pending, EVO_E_SESSION as u8); // на прежний приказ ответа уже не будет
        }
        state.session.number = 0;
        state.ram_status = EVO_E_SESSION as u8;
        if let Some((version, boot_device, caps)) = known {
            state.ram_status = if u32::from(version) < EVO_RAM_SINCE || caps & RAM_CLOSED != 0 {
                EVO_E_ORDER as u8
            } else if caps & DMA == 0 {
                EVO_E_NO_DMA as u8
            } else {
                EVO_OK as u8
            };
            state.sessions = state.sessions.wrapping_add(1).max(1);
            state.session = Session { number: state.sessions, boot_device, version, age: 0 };
            state.started = now;
        }
        let session = state.session;
        // Ответ встаёт в очередь под тем же замком, что и приказы: приказы прежнего сеанса окажутся в ней раньше него, и Evo, которая ждёт ответа,
        // их выбросит, а приказы нового — позже.
        self.world.send(HELLO_ANSWER, &[known.is_none().into()]);
        drop(state);
        match known {
            Some((version, boot, _)) => self.world.print(Level::Info, format_args!("OS.SPG {}.{} connected, boot device {boot}", version >> 8, version & 255)),
            None => {
                let theirs = data.first().copied().unwrap_or(0);
                self.world.print(Level::Error, format_args!("OS.SPG uses protocol {theirs}, this side {PROTOCOL}: refused"));
            }
        }
        self.world.session(session.number, session.boot_device);
    }

    /// `[2][первый сектор LE16][номер приказа]` — Evo просит два сектора для записи; последний нечётный — один. Просьба опоздала — ответ
    /// пустой: Evo закончит тот приказ отказом и ничего не запишет.
    fn pull(&self, data: &[u8]) {
        let now = self.world.millis();
        let mut part = [0; 2 * SECTOR];
        let mut size = 0;
        let mut state = self.state.lock();
        let pending = &mut state.pending;
        if let [2, low, high, number] = *data
            && pending.active
            && pending.kind == Kind::Write
            && number == pending.number
            && let Some(rest) = pending.data.get(usize::from(u16::from_le_bytes([low, high])) * SECTOR..)
            && !rest.is_empty()
        {
            size = rest.len().min(part.len());
            part[..size].copy_from_slice(&rest[..size]);
            pending.moved = now;
        } else {
            state.stats.stale += 1;
        }
        drop(state);
        self.world.send(PULL_ANSWER, &part[..size]);
    }

    /// Канал просит сектор STORE либо всю порцию STORE_SD или STORE_NEMO. Во втором случае перед выдачей байтов и ещё раз
    /// перед разрешением на запись (`block == None`) сверяем весь приказ, включая устройство и номер сектора.
    pub fn give(&self, ask: &[u8], block: Option<&mut [u8]>) -> bool {
        let now = self.world.millis();
        let mut state = self.state.lock();
        let pending = &mut state.pending;
        if !pending.active || ask.first() != Some(&pending.number) {
            state.stats.stale += 1;
            return false;
        }
        match (&mut pending.kind, ask, block) {
            // Канал передаёт исходный запрос и при подтверждении (тогда target == None).
            // Подтверждение может прийти повторно, если его ответ потерялся на линии.
            (Kind::RamWrite { page, phase }, [_, body @ ..], target) if body == ram_order(*page) && pending.data.len() == PAGE => {
                match target {
                    Some(to) if to.len() == PAGE => {
                        to.copy_from_slice(&pending.data);
                        *phase = RamPhase::Given;
                    }
                    None if *phase != RamPhase::New => *phase = RamPhase::Confirmed,
                    _ => return false,
                }
            }
            (Kind::Store { batch_device: None, .. }, &[_, index], Some(to)) if to.len() == SECTOR => {
                let Some(sector) = pending.data.chunks_exact(SECTOR).nth(index.into()) else { return false };
                to.copy_from_slice(sector);
            }
            (Kind::Store { sector, batch_device: Some(device), confirmed }, [_, body @ ..], target)
                if body == disk_order(*device, *sector, (pending.data.len() / SECTOR) as u32) =>
            {
                *confirmed = target.is_none();
                if let Some(to) = target {
                    if to.len() != pending.data.len() {
                        return false;
                    }
                    to.copy_from_slice(&pending.data);
                }
            }
            _ => {
                state.stats.stale += 1;
                return false;
            }
        }
        pending.moved = now;
        true
    }

    /// `[номер приказа][первый сектор LE32][секторы]`, а за секторами чтения — ещё по два байта суммы на каждый. Суммы сверит поток,
    /// который ждёт: канал на это время занимать незачем.
    fn sectors(&self, data: &[u8]) {
        let mut state = self.state.lock();
        let pending = &mut state.pending;
        let fits = match *data {
            [number, a, b, c, d, ref body @ ..] if pending.active && number == pending.number => match pending.kind {
                Kind::RamRead { page } => (u32::from_le_bytes([a, b, c, d]) == (RAM_TAG | u32::from(page)) && body.len() == PAGE).then_some(body),
                Kind::Read { sector, bytes } => (sector == u32::from_le_bytes([a, b, c, d]) && body.len() == bytes).then_some(body),
                Kind::Store { sector, confirmed: true, .. } => (sector == u32::from_le_bytes([a, b, c, d]) && body.len() == pending.data.len()).then_some(body),
                _ => None,
            },
            _ => None,
        };
        match (fits, pending.kind) {
            // Записанное прочитано с диска обратно. Сумм у него нет, да и не нужны: сверяется всё целиком с тем, что просили записать.
            (Some(body), Kind::Store { .. }) => {
                let same = body == &pending.data[..];
                self.finish(pending, if same { EVO_OK as u8 } else { EVO_E_VERIFY as u8 });
            }
            (Some(body), _) => {
                pending.data.clear();
                pending.data.extend_from_slice(body);
                self.finish(pending, EVO_OK as u8);
            }
            (None, _) => state.stats.stale += 1,
        }
    }

    /// `[номер приказа][итог][ответ…]`.
    fn done(&self, data: &[u8]) {
        let mut state = self.state.lock();
        let pending = &mut state.pending;
        if let [number, result, ref answer @ ..] = *data
            && pending.active
            && number == pending.number
        {
            if pending.kind == Kind::Plain {
                pending.data.clear();
                pending.data.extend_from_slice(answer);
            }
            // Удачное чтение и удачная запись со сверкой отвечают секторами. «Получилось» без них — сбой: данных нет.
            let malformed = match pending.kind {
                Kind::RamRead { .. } => !answer.is_empty() || result == EVO_OK as u8,
                Kind::RamWrite { phase, .. } => !answer.is_empty() || result == EVO_OK as u8 && phase != RamPhase::Confirmed,
                Kind::Read { .. } | Kind::Store { .. } => result == EVO_OK as u8,
                _ => false,
            };
            // Запись кончилась, а за ней ждёт ответа вопрос «ESP жива?» ([`Agent::alive`]). Ответ встаёт в очередь здесь, под замком:
            // поток приказов без этого замка итог не заберёт, значит, и следующий приказ окажется в очереди уже за ответом.
            if mem::take(&mut pending.asked) {
                self.world.send(ALIVE_ANSWER, &[0]);
            }
            self.finish(pending, if malformed { EVO_E_SUM as u8 } else { result });
        } else {
            state.stats.stale += 1;
        }
    }

    fn finish(&self, pending: &mut Pending, result: u8) {
        pending.result = Some(result);
        pending.active = false;
        self.world.ring();
    }

    // ---- Приказы: их отдаёт один поток ----

    /// Отдать приказ и дождаться ответа. `body` — его данные после номера; `data` — то, что держит [`Kind`], и туда же придёт ответ.
    fn execute(&self, code: u8, body: &[u8], kind: Kind, data: &mut Vec<u8>, session: u32, limit: u32) -> u8 {
        if body.len() >= crate::channel::FRAME {
            return EVO_E_PARAM as u8;
        }
        let ram = matches!(kind, Kind::RamRead { .. } | Kind::RamWrite { .. });
        let mut order = Vec::with_capacity(body.len() + 1);
        let mut now = self.world.millis();
        let mut sent = now;
        {
            // Сеанс сверяется под тем же замком, под которым приказ становится нынешним: запись, начатая для одной карты, не уйдёт на другую.
            let mut state = self.state.lock();
            if state.session.number == 0 || session != 0 && session != state.session.number {
                return EVO_E_SESSION as u8;
            }
            if ram {
                if session == 0 {
                    return EVO_E_SESSION as u8;
                }
                if state.ram_status != EVO_OK as u8 {
                    return state.ram_status;
                }
            }
            // Загрузчик может занять страницы даже при неудаче. До нового HELLO никакой выдачи кэша.
            if matches!(u32::from(code), EVO_ORDER_PUT | EVO_ORDER_FETCH | EVO_ORDER_CALL | EVO_ORDER_START | EVO_ORDER_RUN_WC) {
                state.ram_status = EVO_E_ORDER as u8;
            }
            state.number = state.number % 255 + 1;
            order.push(state.number);
            state.pending = Pending { active: true, result: None, number: state.number, kind, data: mem::take(data), moved: now, asked: false };
            state.stats.orders += 1;
            order.extend_from_slice(body);
            // И в очередь к Evo он встаёт под этим замком ([`Agent::hello`]). Не вошёл — пошлёт повтор.
            self.world.send(code, &order);
        }
        loop {
            self.world.wait();
            now = self.world.millis();
            let mut state = self.state.lock();
            let pending = &mut state.pending;
            if let Some(result) = pending.result.take() {
                *data = mem::take(&mut pending.data);
                if ram {
                    // HELLO мог сменить сеанс уже после завершения приказа, до пробуждения этого потока.
                    if state.session.number != session {
                        return EVO_E_SESSION as u8;
                    }
                    if matches!(u32::from(result), EVO_E_ORDER | EVO_E_NO_DMA) {
                        state.ram_status = result;
                    }
                }
                return result;
            }
            if now.wrapping_sub(pending.moved) as i32 >= limit as i32 {
                pending.active = false; // опоздавший ответ уже не примется
                *data = mem::take(&mut pending.data);
                state.stats.timeouts += 1;
                break;
            }
            if pending.moved.wrapping_sub(sent) as i32 > 0 {
                sent = pending.moved; // Evo берёт данные: повторять рано
            }
            if (now.wrapping_sub(sent) as i32) < REPEAT as i32 {
                continue;
            }
            state.stats.repeats += 1;
            sent = now;
            self.world.send(code, &order);
        }
        self.world.print(Level::Warning, format_args!("order {code:02X}: no answer for {limit} ms"));
        EVO_E_TIMEOUT as u8
    }

    /// Приказ и ответ на него. `session` — в каком сеансе он имеет смысл, 0 — в любом.
    pub fn order(&self, code: u8, body: &[u8], session: u32, answer: &mut Vec<u8>) -> u8 {
        let disk = matches!(u32::from(code), EVO_ORDER_SYNC | EVO_ORDER_INFO | EVO_ORDER_RUN_WC | EVO_ORDER_FETCH);
        answer.clear();
        if matches!(u32::from(code), EVO_ORDER_RAM_READ | EVO_ORDER_RAM_WRITE | EVO_ORDER_STORE_NEMO) {
            return EVO_E_PARAM as u8;
        }
        let result = self.execute(code, body, Kind::Plain, answer, session, if disk { DISK_PATIENCE } else { PATIENCE });
        if matches!(u32::from(code), EVO_ORDER_RUN_WC | EVO_ORDER_START) && matches!(u32::from(result), EVO_OK | EVO_E_TIMEOUT) {
            // На Evo теперь другая программа, вернёт нас её сброс. Ответа нет — он мог пропасть, тоже считаем, что ушла. Если OS.SPG
            // всё-таки жива, она услышит «ESP тебя не знает» и поздоровается.
            let mut state = self.state.lock();
            state.session.number = 0;
            let boot_device = state.session.boot_device;
            drop(state);
            self.world.session(0, boot_device);
        }
        result
    }
    /// Физическая страница кэша. При отказе в data не остаётся ни прежних, ни полученных байтов.
    pub fn ram_read(&self, page: u8, session: u32, data: &mut Vec<u8>) -> u8 {
        data.clear();
        if !(FIRST..FIRST + COUNT).contains(&usize::from(page)) {
            return EVO_E_PARAM as u8;
        }
        if session == 0 {
            return EVO_E_SESSION as u8;
        }
        if data.try_reserve_exact(PAGE).is_err() {
            return EVO_E_MEMORY as u8;
        }
        let result = self.execute(EVO_ORDER_RAM_READ as u8, &ram_order(page), Kind::RamRead { page }, data, session, PATIENCE);
        if result != EVO_OK as u8 {
            data.clear();
        }
        result
    }
    /// Передаёт одну страницу. Успех требует эха всей страницы и отдельного DONE после переноса в RAM.
    pub fn ram_write(&self, page: u8, session: u32, data: &mut Vec<u8>) -> u8 {
        if !(FIRST..FIRST + COUNT).contains(&usize::from(page)) || data.len() != PAGE {
            return EVO_E_PARAM as u8;
        }
        let kind = Kind::RamWrite { page, phase: RamPhase::New };
        self.execute(EVO_ORDER_RAM_WRITE as u8, &ram_order(page), kind, data, session, PATIENCE)
    }
    /// Для обычных данных сверяем суммы. Плеер может отдельно запросить поток с Nemo.
    pub fn read(&self, device: u8, sector: u32, count: u32, session: u32, data: &mut Vec<u8>) -> u8 {
        if !(1..=EVO_SECTORS).contains(&count) {
            return EVO_E_PARAM as u8;
        }
        let count_of = count as usize;
        let physical = u32::from(device) & !EVO_READ_FAST;
        let fast_read = matches!(physical, EVO_NEMO_MASTER | EVO_NEMO_SLAVE) && u32::from(device) != physical;
        let raw = fast_read && u32::from(self.session().version) >= EVO_READ_FAST_SINCE;
        let number = if fast_read { physical as u8 } else { device };
        let order = disk_order(number, sector, if raw { count | EVO_READ_FAST } else { count });
        let bytes = count_of * if raw { SECTOR } else { SECTOR + 2 };
        let result = self.execute(EVO_ORDER_READ as u8, &order, Kind::Read { sector, bytes }, data, session, DISK_PATIENCE);
        if raw || result != EVO_OK as u8 {
            return result;
        }
        let (sectors, sums) = data.split_at(count_of * SECTOR);
        let good = sectors.chunks_exact(SECTOR).zip(sums.chunks_exact(2)).all(|(sector, sum)| match u32::from(device) {
            EVO_SD | EVO_SD2 => sd_sum(sector) == u16::from_be_bytes([sum[0], sum[1]]),
            _ => ide_sum(sector) == u16::from_le_bytes([sum[0], sum[1]]),
        });
        if !good {
            self.state.lock().stats.bad_sums += 1;
            return EVO_E_SUM as u8;
        }
        data.truncate(count_of * SECTOR);
        result
    }
    /// Записать секторы: столько, сколько в `data`.
    pub fn write(&self, device: u8, sector: u32, data: &mut Vec<u8>, session: u32) -> u8 {
        let count = (data.len() / SECTOR) as u32;
        if !(1..=EVO_SECTORS).contains(&count) || !data.len().is_multiple_of(SECTOR) {
            return EVO_E_PARAM as u8;
        }
        self.execute(EVO_ORDER_WRITE as u8, &disk_order(device, sector, count), Kind::Write, data, session, DISK_PATIENCE)
    }
}

impl<W: World> Agent<W> {
    /// Записать секторы и сверить, что на диске именно они: столько, сколько в `data`. Не то — `EVO_E_VERIFY`.
    ///
    /// OS.SPG с версии 0.5 делает это одним приказом: берёт секторы блоками прямо в свою память, пишет, читает обратно и присылает
    /// прочитанное. По SPI одним DMA уходит до 16 КБ на SD с 0.9 (в 0.8 до 8 КБ) и на Nemo с 0.16.
    /// До 0.5 нужны два приказа — запись и чтение.
    pub fn store(&self, device: u8, sector: u32, data: &mut Vec<u8>, session: u32) -> u8 {
        let count = (data.len() / SECTOR) as u32;
        let current = self.session();
        let version = u32::from(current.version);
        let (code, limit) = store_order(u32::from(device), version);
        if !(1..=limit).contains(&count) || !data.len().is_multiple_of(SECTOR) {
            return EVO_E_PARAM as u8;
        }
        let last = if matches!(u32::from(device), EVO_NEMO_MASTER | EVO_NEMO_SLAVE) { 0x0FFF_FFFF } else { u32::MAX };
        if sector > last - (count - 1) {
            return EVO_E_PARAM as u8;
        }
        let session = if session == 0 { current.number } else { session };
        if version >= EVO_STORE_SINCE {
            let batch = code != EVO_ORDER_STORE;
            let kind = Kind::Store { sector, batch_device: batch.then_some(device), confirmed: !batch };
            return self.execute(code as u8, &disk_order(device, sector, count), kind, data, session, DISK_PATIENCE);
        }
        let result = self.write(device, sector, data, session);
        if result != EVO_OK as u8 {
            return result;
        }
        let mut back = Vec::new();
        let result = self.read(device, sector, count, session, &mut back);
        if result != EVO_OK as u8 {
            return result;
        }
        if back == *data { EVO_OK as u8 } else { EVO_E_VERIFY as u8 }
    }
}

pub fn store_limit(device: u32, version: u32) -> u32 {
    store_order(device, version).1
}

fn store_order(device: u32, version: u32) -> (u32, u32) {
    match device {
        EVO_NEMO_MASTER | EVO_NEMO_SLAVE if version >= EVO_STORE_NEMO_SINCE => (EVO_ORDER_STORE_NEMO, EVO_NEMO_STORE_SECTORS),
        EVO_SD | EVO_SD2 if version >= EVO_STORE_SD_16K_SINCE => (EVO_ORDER_STORE_SD, EVO_SD_STORE_SECTORS),
        EVO_SD | EVO_SD2 if version >= EVO_STORE_SD_SINCE => (EVO_ORDER_STORE_SD, EVO_SD_STORE_08_SECTORS),
        _ => (EVO_ORDER_STORE, EVO_SECTORS),
    }
}

fn disk_order(device: u8, sector: u32, count: u32) -> [u8; 6] {
    let [a, b, c, d] = sector.to_le_bytes();
    [device, a, b, c, d, count as u8]
}

/// CRC16, многочлен 1021, начало 0 — её считает сама карта SD.
fn sd_sum(sector: &[u8]) -> u16 {
    static TABLE: [u16; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = (i as u16) << 8;
            let mut bit = 0;
            while bit < 8 {
                c = if c & 0x8000 != 0 { c << 1 ^ 0x1021 } else { c << 1 };
                bit += 1;
            }
            table[i] = c;
            i += 1;
        }
        table
    };
    sector.iter().fold(0, |crc: u16, &byte| crc << 8 ^ TABLE[usize::from((crc >> 8) as u8 ^ byte)])
}
/// Сумма 256 слов и A55A — её считает Z80: у диска IDE своей нет.
fn ide_sum(sector: &[u8]) -> u16 {
    sector.chunks_exact(2).fold(0xA55A, |sum: u16, word| sum.wrapping_add(u16::from_le_bytes([word[0], word[1]])))
}
