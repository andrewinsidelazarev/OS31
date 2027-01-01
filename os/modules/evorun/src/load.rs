//! Исполнить план: всё — в память Evo, потом передать ей управление.
//!
//! ОТКУДА БАЙТЫ. Файл лежит на диске самой Evo — она читает его сама приказом FETCH: нужно лишь сказать, в каких он секторах. С остальных
//! дисков его читаем мы и шлём приказами PUT.
use crate::{
    disk::{self, Direct},
    hobeta,
    plan::{HEAD, Look, PAGE, Plan, Routine, Step},
    sha256::sha256,
    spg,
};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use os::{
    Error, Request, Result,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    evo::{Evo, Refusal, Session},
    evorun::{Trouble, kind},
    files::{File, Files, guard},
};

/// Столько байтов помещается в один приказ PUT, а FETCH читает не больше страницы.
const PUT: usize = 1020;
const SECTOR: u32 = 512;
/// Карта могла запнуться: OS.SPG включит её заново, и сектор прочитается.
const TRIES: usize = 3;

/// Как идёт запуск. Отвечает на это главный поток, а грузит рабочий.
pub static GOING: AtomicBool = AtomicBool::new(false);
pub static DONE: AtomicU32 = AtomicU32::new(0);
pub static TOTAL: AtomicU32 = AtomicU32::new(0);
pub static STOP: AtomicBool = AtomicBool::new(false);

/// Файл прочитан, а запустить его нельзя.
fn program(why: u32) -> Trouble {
    Trouble { error: Error::BAD_MODULE, why, detail: 0 }
}
fn refused(why: Refusal) -> Trouble {
    match why.0 {
        EVO_E_SESSION => Trouble { error: Error::NO_MEDIA, why: EVORUN_E_NO_EVO, detail: 0 },
        detail => Trouble { error: Error::IO, why: EVORUN_E_ORDER, detail },
    }
}
/// Ошибка службы files.
fn file(error: Error) -> Trouble {
    Trouble { error, why: EVORUN_E_FILE, detail: 0 }
}

/// Диск Evo, на котором лежит файл: `/evo` — загрузочный, у остальных имя своё. Второй раздел — тот же диск: `/evo-p2`, `/evo-sd1-p2`.
fn device(path: &str, boot: u32) -> Option<u32> {
    let volume = path.split('/').nth(1)?;
    let disk = match volume.rsplit_once("-p") {
        Some((disk, part)) if !part.is_empty() && part.bytes().all(|digit| digit.is_ascii_digit()) => disk,
        _ => volume,
    };
    let names = [("evo-sd1", EVO_SD), ("evo-sd2", EVO_SD2), ("evo-nemo1", EVO_NEMO_MASTER), ("evo-nemo2", EVO_NEMO_SLAVE)];
    let more = [("evo", boot), ("evo-smuc1", EVO_SMUC_MASTER), ("evo-smuc2", EVO_SMUC_SLAVE)];
    names.iter().chain(&more).find(|(name, _)| *name == disk).map(|(_, device)| *device)
}

/// Открытый файл и всё, что о нём известно.
struct Program<'a> {
    file: File<'a>,
    /// Настоящий путь: все ссылки уже пройдены.
    path: String,
    head: Vec<u8>,
    look: Look,
}
impl<'a> Program<'a> {
    fn open(files: &'a Files, path: &str) -> Result<Program<'a>> {
        let path = files.real(path)?;
        let file = files.file(&path, FILES_FOR_READ)?;
        let mut head = vec![0; HEAD];
        let got = file.read_at(0, &mut head)?;
        head.truncate(got);
        let look = match kind(&path) {
            EVORUN_SPG => spg::look(&head, file.size()),
            EVORUN_HOBETA => hobeta::look(&head),
            EVORUN_TRD | EVORUN_SCL => disk::look(&head, file.size()),
            _ => Look::bad(0, EVORUN_E_KIND),
        };
        Ok(Program { file, path, head, look })
    }
    fn mark(&self) -> Result<[u8; 32]> {
        let size = self.file.size();
        if self.look.kind == EVORUN_TRD {
            return Ok(sha256(&[&size.to_le_bytes(), &self.head[..self.head.len().min(disk::HEAD)]]));
        }
        let mut tail = vec![0; HEAD];
        let got = self.file.read_at(size.saturating_sub(HEAD as u64), &mut tail)?;
        Ok(sha256(&[&size.to_le_bytes(), &self.head, &tail[..got]]))
    }
}

pub fn look(files: &Files, evo: &Evo, path: &str) -> Result<evorun_about> {
    let opened = Program::open(files, path)?;
    let look = &opened.look;
    let mut about = evorun_about { kind: look.kind, problem: look.problem, clock: look.clock, ..Default::default() };
    about.mark = opened.mark()?;
    let end = look.title.floor_char_boundary(about.title.len() - 1);
    about.title[..end].copy_from_slice(&look.title.as_bytes()[..end]);
    let direct = || device(&opened.path, evo.session().boot_device).and_then(disk::drive).is_some();
    // Образ в архиве лежит сжатым: Evo его сама не прочтёт и записать в него не сможет.
    about.saves = (look.kind == EVORUN_TRD && direct() && opened.file.pieces().is_ok_and(|(_, block)| block == SECTOR)).into();
    Ok(about)
}

pub fn start(files: &Files, evo: &Evo, request: &Request, path: &str) -> Result<(), Trouble> {
    let session = evo.session();
    if session.number == 0 {
        return Err(Trouble { error: Error::NO_MEDIA, why: EVORUN_E_NO_EVO, detail: 0 });
    }
    if session.version < EVO_PROGRAMS_SINCE {
        return Err(Trouble { error: Error::ABSENT, why: EVORUN_E_OLD_AGENT, detail: 0 });
    }
    // Та ли карта на месте: номера секторов с прежней положили бы в память неизвестно что.
    // Диска с таким именем может не быть вовсе: диск IDE, которого у Evo нет, служба evodisk из списка убирает. Тогда
    // служба files отвечает «не найдено» — но человеку важно другое: нет не файла, а диска, на котором он лежал.
    let no_disk = |error| {
        let volume = path.strip_prefix('/').and_then(|rest| rest.split('/').next()).unwrap_or("");
        let known = files.volumes().is_ok_and(|all| all.iter().any(|one| one.name == volume));
        if error == Error::NOT_FOUND && !volume.is_empty() && !known { Error::NO_MEDIA } else { error }
    };
    let path = files.real(path).map_err(|error| file(no_disk(error)))?;
    let device = device(&path, session.boot_device);
    if device.is_some() {
        let volume = path[1..].split('/').next().unwrap_or("");
        files.check(&format!("/{volume}")).map_err(|error| file(if error == Error::NOT_FOUND { Error::NO_MEDIA } else { error }))?;
    }
    let opened = Program::open(files, &path).map_err(file)?;
    if opened.look.problem != 0 {
        return Err(program(opened.look.problem));
    }
    let place = match device.map(|device| (device, opened.file.pieces())) {
        Some((device, Ok((pieces, block)))) => Some((device, pieces, block)),
        // Файл лежит в архиве: на диске его байтов нет, пошлём их сами.
        None | Some((_, Err(Error::NO_OPERATION))) => None,
        Some((_, Err(error))) => return Err(file(error)),
    };
    let place = place.filter(|(_, _, block)| *block == SECTOR).map(|(device, pieces, _)| Place { device, pieces });
    let loader = Loader { evo, session, request, file: &opened.file, place };
    let plan = loader.plan(&opened)?;
    // Уже первый PUT/FETCH меняет память Evo. До конца START защита не даст начать новую запись или проверку.
    let _guard = guard(FILES_BUSY_EVO).map_err(file)?;
    save(files, request)?; // откажет диск — узнаем до загрузки, а не через десять секунд
    let total: usize = plan.steps.iter().map(Step::size).sum();
    DONE.store(0, Ordering::Relaxed);
    TOTAL.store(total as u32, Ordering::Relaxed);
    os::info!("loading {}, {} KB", path, total.div_ceil(1024));
    let began = os::clock_us();
    for step in &plan.steps {
        loader.step(step)?;
    }
    save(files, request)?; // пока грузили, могли записать ещё
    os::info!("loaded in {} ms, handing Evo over to it", (os::clock_us() - began) / 1000);
    let (page, at) = plan.last;
    let [low, high] = at.to_le_bytes();
    loader.order(EVO_ORDER_START, &[page, low, high, plan.variables.into()])
}

/// Всё записанное на диски Evo — на места: сейчас она станет чужой. Не сохранилось — терять ли это, решает человек (`arg1`).
fn save(files: &Files, request: &Request) -> Result<(), Trouble> {
    let sure = request.arg()[1] == 1;
    let volumes = files.volumes().map_err(file)?;
    let mut unsaved = None;
    for (number, volume) in volumes.iter().enumerate() {
        let name = format!("/{}", volume.name);
        if (volume.name == "evo" || volume.name.starts_with("evo-"))
            && volume.state == FILES_VOLUME_READY
            && let Err(error) = files.flush(&name)
        {
            if error != Error::IO {
                return Err(file(error));
            }
            os::error!("volume {name} not saved: {error}");
            unsaved = unsaved.or(Some(Trouble { error, why: EVORUN_E_DISK, detail: number as u32 }));
        }
    }
    unsaved.filter(|_| !sure).map_or(Ok(()), Err)
}
/// Где файл лежит на диске Evo.
struct Place {
    device: u32,
    pieces: Vec<(u32, u32)>,
}
struct Loader<'a> {
    evo: &'a Evo,
    session: Session,
    request: &'a Request,
    file: &'a File<'a>,
    place: Option<Place>,
}
impl Loader<'_> {
    fn plan(&self, opened: &Program) -> Result<Plan, Trouble> {
        let (head, size, kind) = (&opened.head, opened.file.size(), opened.look.kind);
        Ok(match kind {
            EVORUN_SPG => spg::plan(head, size),
            EVORUN_HOBETA => hobeta::plan(head, size),
            _ => {
                let name = opened.path.rsplit('/').next().unwrap_or("");
                disk::plan(kind, head, size, name, self.request.arg()[0].to_le_bytes(), self.direct(kind)?)
            }
        })
    }
    /// Может ли игра читать образ прямо с диска.
    fn direct(&self, kind: u32) -> Result<Option<Direct>, Trouble> {
        let place = self.place.as_ref().filter(|_| kind == EVORUN_TRD);
        let Some((place, drive)) = place.and_then(|place| Some((place, disk::drive(place.device)?))) else { return Ok(None) };
        let mut info = [0; EVO_ANSWER as usize];
        self.evo.order(EVO_ORDER_INFO, self.session.number, &[place.device as u8], &mut info).map_err(refused)?; // первый байт: 1 — карта SD
        Ok(Some(Direct { drive, by_blocks: info[0] != 1 || info[1] != 0, pieces: place.pieces.clone() }))
    }
    fn step(&self, step: &Step) -> Result<(), Trouble> {
        match step {
            Step::Put { page, offset, data } => self.put(*page, *offset, data),
            Step::File { from, size, page, offset } => self.piece(*from, *size, *page, *offset),
            Step::Call(Routine { pages, address, hl, de, ix }) => {
                let mut order = pages.to_vec();
                [address, hl, de, ix].iter().for_each(|word| order.extend(word.to_le_bytes()));
                self.order(EVO_ORDER_CALL, &order)
            }
        }
    }
    fn put(&self, page: u8, offset: usize, data: &[u8]) -> Result<(), Trouble> {
        let mut at = usize::from(page) * PAGE + offset;
        let mut rest = data;
        while !rest.is_empty() {
            let (part, more) = rest.split_at(rest.len().min(PUT).min(PAGE - at % PAGE));
            let mut order = place(at).to_vec();
            order.extend(part);
            self.order(EVO_ORDER_PUT, &order)?;
            DONE.fetch_add(part.len() as u32, Ordering::Relaxed);
            (at, rest) = (at + part.len(), more);
        }
        Ok(())
    }
    /// Кусок файла — в память.
    fn piece(&self, from: u64, size: usize, page: u8, offset: usize) -> Result<(), Trouble> {
        let (mut from, mut left, mut at) = (from, size, usize::from(page) * PAGE + offset);
        let mut buffer = if self.place.is_none() { vec![0; PAGE] } else { Vec::new() };
        while left > 0 {
            let part = match &self.place {
                Some(place) => self.fetch(place, from, left, at)?,
                None => {
                    let part = left.min(PAGE - at % PAGE);
                    if self.file.read_at(from, &mut buffer[..part]).map_err(file)? != part {
                        return Err(program(EVORUN_E_BROKEN));
                    }
                    let [page, low, high] = place(at);
                    self.put(page, usize::from(u16::from_le_bytes([low, high])), &buffer[..part])?;
                    part
                }
            };
            (from, left, at) = (from + part as u64, left - part, at + part);
        }
        Ok(())
    }
    /// Прочитать с диска Evo столько, сколько лежит подряд. Ответ — сколько прочитано.
    fn fetch(&self, disk: &Place, from: u64, left: usize, at: usize) -> Result<usize, Trouble> {
        let (mut sector, skip) = ((from / u64::from(SECTOR)) as u32, (from % u64::from(SECTOR)) as usize);
        let run = disk.pieces.iter().find_map(|&(first, count)| {
            let here = sector < count;
            if !here {
                sector -= count;
            }
            here.then(|| (first + sector, count - sector))
        });
        let (first, count) = run.ok_or(program(EVORUN_E_BROKEN))?;
        let there = u64::from(count) * u64::from(SECTOR) - skip as u64; // сектора подряд могут занять и больше 4 ГБ
        let part = left.min(PAGE).min(there.min(PAGE as u64) as usize);
        let mut order = vec![disk.device as u8];
        order.extend(first.to_le_bytes());
        order.extend((skip as u16).to_le_bytes());
        order.extend((part as u16).to_le_bytes());
        order.extend(place(at));
        for left in (0..TRIES).rev() {
            match self.order(EVO_ORDER_FETCH, &order) {
                Err(Trouble { why: EVORUN_E_ORDER, detail: code, .. }) if left > 0 && code >= EVO_E_SD_SILENT => {
                    os::warn!("sector {first}: {}, trying again", Refusal(code).text());
                }
                done => {
                    done?;
                    break;
                }
            }
        }
        DONE.fetch_add(part as u32, Ordering::Relaxed);
        Ok(part)
    }
    fn order(&self, code: u32, data: &[u8]) -> Result<(), Trouble> {
        if STOP.load(Ordering::Relaxed) || self.request.given_up() {
            return Err(Trouble { error: Error::STOPPED, why: 0, detail: 0 });
        }
        self.evo.order(code, self.session.number, data, &mut []).map(drop).map_err(refused)
    }
}
/// Место в памяти Evo: страница и смещение в ней.
fn place(at: usize) -> [u8; 3] {
    let [low, high] = ((at % PAGE) as u16).to_le_bytes();
    [(at / PAGE) as u8, low, high]
}
