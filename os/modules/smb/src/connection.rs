//! Разговор с одним клиентом: команда за командой, в том порядке, в каком пришли.
use crate::{
    hash::{derive, sha512},
    info::{self, About, Disk},
    login::{Login, Step, hello},
    moving::{Moving, Part},
    outbox::{Later, SEND, Signer, deliver},
    pipe::Pipe,
    share::{Guest, fits, is_system, system_shown},
    tree::{self, APPEND, CHANGES, DELETE, EVERYTHING, EXECUTE, Node, ONLY_READ, READ_DATA, WRITE_DATA, Wanted},
    watch::{self, Watch},
    wire::*,
};
use core::time::Duration;
use os::{
    Error, Mutex,
    abi::*,
    alloc::{collections::BTreeMap, format, string::String, sync::Arc, vec, vec::Vec},
    files::Info,
    time::Clock,
};

/// Самое большое чтение и ответ.
const LARGEST: u32 = 256 * 1024;
/// Один WRITE с заголовком должен помещаться целиком в окно TCP (128 КиБ).
/// Пока предыдущий запрос пишет на SD, сеть уже может принять следующий.
/// Windows требует минимум 64 КиБ. На чтение и на разбор входящих пакетов это не влияет.
const WRITE_SIZE: u32 = 64 * 1024;
const LONGEST: usize = LARGEST as usize + 64 * 1024;
/// Сколько вопросов клиент может прислать, не дожидаясь ответов (по 64 КБ).
const CREDITS: u32 = 64;
const FILES: usize = 512;

const RESPONSE: u32 = 1;
const ASYNC: u32 = 2;
const RELATED: u32 = 4;
const SIGNED: u32 = 8;
const SMB: &[u8] = b"\xFESMB";

/// Номер открытого файла. Один на всю службу: по нему отличают, чей замок в общем файле.
static NEXT: Mutex<u64> = Mutex::new(0);
/// Кто вошёл: номер сеанса и клиент. Вернувшийся после обрыва назовёт прежний номер — и прежнее соединение закроем сразу.
static PEOPLE: Mutex<Vec<(u64, Arc<Guest>)>> = Mutex::new(Vec::new());
/// Число, по которому клиент узнаёт, что это тот же сервер.
static SERVER: Mutex<[u8; 16]> = Mutex::new([0; 16]);

fn next_number() -> u64 {
    let mut next = NEXT.lock();
    if *next == 0 {
        let mut random = [0; 8];
        let _ = os::random(&mut random);
        *next = u64::from_le_bytes(random) >> 16 | 1;
    }
    *next += 1;
    *next
}
fn server_number() -> [u8; 16] {
    let mut number = SERVER.lock();
    if *number == [0; 16] {
        let _ = os::random(&mut *number);
        // Так у GUID помечают «число случайное» (версия 4).
        number[7] = number[7] & 0x0F | 0x40;
        number[8] = number[8] & 0x3F | 0x80;
    }
    *number
}

/// Разговор закончен. Клиент ушёл — слов нет; прислал то, чего не понять, — здесь написано, что именно.
struct Over(Option<&'static str>);
type Talk<T = ()> = Result<T, Over>;
impl From<Error> for Over {
    fn from(_: Error) -> Over {
        Over(None)
    }
}
const fn nonsense(what: &'static str) -> Over {
    Over(Some(what))
}

pub fn talk(guest: &Arc<Guest>) {
    let name = guest.net.link(0).map(|link| link.name).filter(|name| !name.is_empty()).unwrap_or_else(|| OS_HOST.into());
    let mut connection = Connection {
        guest,
        name,
        clock: Clock::open().ok(),
        dialect: 0,
        client: Vec::new(),
        aes: false,
        hash: [0; 64],
        sessions: Vec::new(),
        opens: BTreeMap::new(),
        next_tree: 1,
        credits: 1,
        last: Last { session: 0, tree: 0, open: Err(FILE_CLOSED) },
        then: Then::Nothing,
        moving: Moving::default(),
        carried: BTreeMap::new(),
    };
    if let Err(Over(Some(what))) = connection.run() {
        os::warn!("{}: {what}, disconnected", guest.from);
    }
    connection.drop_opens(|_| true, false);
    watch::forget(guest);
    PEOPLE.lock().retain(|(_, other)| !Arc::ptr_eq(other, guest));
    deliver();
}

struct Connection<'a> {
    guest: &'a Arc<Guest>,
    name: String,
    clock: Option<Clock>,
    /// Версия протокола: 0x0202 … 0x0311, 0 — ещё не договорились.
    dialect: u16,
    /// С чем клиент пришёл договариваться: потом он спросит ещё раз, под подписью, не подменил ли кто его слова.
    client: Vec<u8>,
    /// Что сейчас передаём — для виджета на экране, и сколько прошло каждого открытого файла.
    moving: Moving,
    carried: BTreeMap<u64, u64>,
    /// Подписывать AES, а не SHA-256.
    aes: bool,
    /// Хеш начала разговора (3.1.1).
    hash: [u8; 64],
    sessions: Vec<Session>,
    opens: BTreeMap<u64, Open>,
    next_tree: u32,
    /// Сколько вопросов клиент ещё вправе прислать.
    credits: u32,
    last: Last,
    then: Then,
}
/// Что назвала прошлая команда: следующая в той же пачке может сказать «то же самое».
struct Last {
    session: u64,
    tree: u32,
    open: Done<u64>,
}
/// Что сделать, когда ответ готов и подписан.
enum Then {
    Nothing,
    /// Клиент вышел: забыть его сеанс.
    Forget(u64),
    /// Добавить ответ в хеш начала разговора.
    HashConnection,
    HashSession(u64),
}

struct Session {
    id: u64,
    login: Option<Login>,
    hash: [u8; 64],
    signer: Option<Signer>,
    /// Клиент требует подписывать всё.
    strict: bool,
    trees: Vec<(u32, Place)>,
}
#[derive(Clone)]
enum Place {
    Disk(Disk),
    Pipes,
}

enum What {
    File(Arc<Node>),
    Pipe(Pipe),
}
struct Open {
    what: What,
    session: u64,
    tree: u32,
    access: u32,
    delete: bool,
    listing: Option<Listing>,
    watch: Option<Arc<Watch>>,
}
struct Listing {
    items: Vec<(String, Info)>,
    next: usize,
    mask: String,
}

/// Заголовок команды.
struct Header {
    charge: u16,
    command: u16,
    credits: u16,
    flags: u32,
    next: u32,
    message: u64,
    later: u64,
    tree: u32,
    session: u64,
}
impl Header {
    fn read(m: &[u8]) -> Done<Header> {
        if m.len() < 66 || !m.starts_with(SMB) || u16_at(m, 4)? != 64 {
            return Err(INVALID_PARAMETER);
        }
        Ok(Header {
            charge: u16_at(m, 6)?,
            command: u16_at(m, 12)?,
            credits: u16_at(m, 14)?,
            flags: u32_at(m, 16)?,
            next: u32_at(m, 20)?,
            message: u64_at(m, 24)?,
            later: u64_at(m, 32)?,
            tree: u32_at(m, 36)?,
            session: u64_at(m, 40)?,
        })
    }
}
const NEGOTIATE: u16 = 0;
const SESSION_SETUP: u16 = 1;
const CANCEL: u16 = 12;
const ECHO: u16 = 13;

/// Чем кончилась команда.
enum Outcome {
    /// Ответ готов. Код — не обязательно «всё хорошо»: «это не всё» и «продолжай» тоже идут с телом.
    Ready(u32),
    /// Отвечать не нужно, или клиент уже получил «принято», а сам ответ придёт позже (`outbox.rs`).
    Silent,
}
use Outcome::*;

impl Connection<'_> {
    fn run(&mut self) -> Talk {
        let (mut input, mut out) = (Vec::new(), Vec::new());
        loop {
            let mut head = [0; 4];
            let wait = if self.inside() { Duration::from_secs(900) } else { Duration::from_secs(60) };
            match self.guest.socket.receive_all(&mut head, wait) {
                // Молчит четверть часа. Держит открытые файлы — пусть; нет — место нужнее другим.
                Err(Error::TIMEOUT) if self.inside() && !self.opens.is_empty() => {
                    (input, out) = (Vec::new(), Vec::new());
                    continue;
                }
                other => other?,
            }
            let size = u32::from_be_bytes(head) as usize;
            if head[0] == 0x85 {
                continue; // «я ещё здесь»
            }
            if size > LONGEST {
                return Err(nonsense("not an SMB client or a message that is too long"));
            }
            input.resize(size, 0);
            self.guest.socket.receive_all(&mut input, SEND)?;
            out.clear();
            out.zeros(4);
            self.message(&input, &mut out)?;
            deliver();
            if out.len() > 4 {
                let size = (out.len() - 4) as u32;
                out[..4].copy_from_slice(&size.to_be_bytes());
                self.guest.socket.send(&out, SEND)?;
            }
        }
    }
    fn inside(&self) -> bool {
        self.sessions.iter().any(|session| session.signer.is_some())
    }

    /// Одно сообщение: команда или пачка команд. Ответы на пачку идут одним сообщением.
    fn message(&mut self, input: &[u8], out: &mut Vec<u8>) -> Talk {
        if input.starts_with(b"\xFFSMB\x72") {
            return self.old_hello(input, out);
        }
        let mut rest = input;
        let mut answers: Vec<(usize, Option<Signer>)> = Vec::new();
        loop {
            let header = Header::read(rest).map_err(|_| nonsense("not an SMB2 message"))?;
            let size = header.next as usize;
            let this = if size == 0 { rest } else { rest.get(..size).filter(|_| size.is_multiple_of(8)).ok_or(nonsense("a broken compound message"))? };
            if !answers.is_empty() {
                out.align(4, 8);
            }
            let start = out.len();
            if self.command(&header, this, out)? {
                let signer = self.signer_for(&header, out, start);
                answers.push((start, signer));
            } else {
                out.truncate(start);
            }
            if size == 0 {
                break;
            }
            rest = &rest[size..];
        }
        for (i, (start, signer)) in answers.iter().enumerate() {
            let end = answers.get(i + 1).map_or(out.len(), |(next, _)| *next);
            if end != out.len() {
                out.set32(start + 20, (end - start) as u32);
            }
            if let Some(signer) = signer {
                signer.sign(&mut out[*start..end]);
            }
        }
        match core::mem::replace(&mut self.then, Then::Nothing) {
            Then::Nothing => {}
            Then::Forget(id) => self.sessions.retain(|session| session.id != id),
            Then::HashConnection => self.hash = sha512(&[&self.hash, &out[4..]]),
            Then::HashSession(id) => {
                if let Some(session) = self.sessions.iter_mut().find(|session| session.id == id) {
                    session.hash = sha512(&[&session.hash, &out[4..]]);
                }
            }
        }
        Ok(())
    }

    /// Подписываем то, на что подписан вопрос, а клиенту, который этого требует, — всё. И конец входа: им сервер
    /// доказывает, что тоже знает пароль.
    fn signer_for(&self, header: &Header, out: &[u8], start: usize) -> Option<Signer> {
        let id = u64_at(out, start + 40).ok()?;
        let session = self.sessions.iter().find(|session| session.id == id)?;
        let status = u32_at(out, start + 8).ok()?;
        let entered = header.command == SESSION_SETUP && status == SUCCESS && self.dialect >= 0x0300;
        if entered || session.strict && status != MORE_PROCESSING_REQUIRED || header.flags & SIGNED != 0 { session.signer.clone() } else { None }
    }

    /// Одна команда: заголовок ответа, само дело, ошибка. `false` — отвечать нечего.
    fn command(&mut self, header: &Header, m: &[u8], out: &mut Vec<u8>) -> Talk<bool> {
        let start = out.len();
        if header.flags & RELATED != 0 {
            // «Тот же сеанс и тот же диск, что в прошлой команде».
        } else {
            (self.last.session, self.last.tree, self.last.open) = (header.session, header.tree, Err(FILE_CLOSED));
        }
        out.extend_from_slice(b"\xFESMB\x40\0");
        out.p16(header.charge);
        out.zeros(56);
        let outcome = self.work(header, m, out);
        let status = match outcome {
            Ok(Silent) => return Ok(false),
            Ok(Ready(status)) => status,
            Err(status) => status,
        };
        if header.command == NEGOTIATE && self.dialect == 0 {
            return Err(nonsense("no common SMB version"));
        }
        if out.len() == start + 64 || outcome.is_err() {
            out.truncate(start + 64);
            out.extend_from_slice(&[9, 0, 0, 0, 0, 0, 0, 0, 0]); // тело ответа с ошибкой
        }
        // Кредиты: сколько вопросов клиент вправе прислать, не дожидаясь ответов.
        self.credits = self.credits.saturating_sub(header.charge.max(1).into());
        let give = u32::from(header.credits.max(1)).min(CREDITS.saturating_sub(self.credits)).max(u32::from(self.credits == 0));
        self.credits += give;
        out.set32(start + 8, status);
        out.set16(start + 12, header.command);
        out.set16(start + 14, give as u16);
        out.set32(start + 16, RESPONSE | header.flags & RELATED);
        out[start + 24..start + 32].copy_from_slice(&header.message.to_le_bytes());
        out.set32(start + 36, self.last.tree);
        out[start + 40..start + 48].copy_from_slice(&self.last.session.to_le_bytes());
        Ok(true)
    }

    fn work(&mut self, header: &Header, m: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        const SIZES: [u16; 19] = [36, 25, 4, 9, 4, 57, 24, 24, 49, 49, 48, 57, 4, 4, 33, 32, 41, 33, 24];
        let command = header.command;
        if u16_at(m, 64)? != *SIZES.get(usize::from(command)).ok_or(INVALID_PARAMETER)? {
            return Err(INVALID_PARAMETER);
        }
        if (command == NEGOTIATE) != (self.dialect == 0 || self.dialect == 0x02FF) {
            return Err(INVALID_PARAMETER);
        }
        match command {
            NEGOTIATE => return self.negotiate(m, out),
            SESSION_SETUP => return self.session_setup(header, m, out),
            _ => {}
        }
        let session = self.sessions.iter().find(|session| session.id == self.last.session);
        if let Some(Session { signer: Some(signer), strict, .. }) = session {
            if header.flags & SIGNED != 0 && !signer.check(m) || header.flags & SIGNED == 0 && *strict && command != CANCEL {
                return Err(ACCESS_DENIED);
            }
        } else if command != ECHO && command != CANCEL {
            return Err(USER_SESSION_DELETED);
        }
        let b = &m[64..];
        match command {
            2 => {
                let id = self.last.session;
                self.drop_opens(|open| open.session == id, true);
                self.then = Then::Forget(id);
                PEOPLE.lock().retain(|(other, _)| *other != id);
                out.p32(4);
                Ok(Ready(SUCCESS))
            }
            3 => self.tree_connect(m, out),
            4 => {
                let (session, tree) = (self.last.session, self.last.tree);
                self.place()?;
                self.drop_opens(|open| open.session == session && open.tree == tree, true);
                self.session()?.trees.retain(|(id, _)| *id != tree);
                out.p32(4);
                Ok(Ready(SUCCESS))
            }
            5 => {
                let made = self.create(m, out);
                self.last.open = made;
                made.map(|_| Ready(SUCCESS))
            }
            6 => self.close(b, out),
            7 => {
                if let What::File(node) = &self.open_at(b, 8)?.1.what {
                    node.sync()?;
                }
                out.p32(4);
                Ok(Ready(SUCCESS))
            }
            8 => self.read(b, out),
            9 => self.write(m, out),
            10 => self.lock(header, b, out),
            11 => self.ioctl(header, m, out),
            CANCEL => {
                let guest = self.guest;
                let (message, later) = (header.message, header.later);
                let which = |one: &Later| Arc::ptr_eq(&one.guest, guest) && if header.flags & ASYNC != 0 { one.id == later } else { one.message == message };
                for open in self.opens.values() {
                    if let Some(watch) = &open.watch {
                        watch.cancel(which);
                    }
                    if let What::File(node) = &open.what {
                        node.cancel(which);
                    }
                }
                Ok(Silent)
            }
            ECHO => {
                out.p32(4);
                Ok(Ready(SUCCESS))
            }
            14 => self.list(m, out),
            15 => self.watch(header, b),
            16 => self.query(m, out),
            17 => self.set(m, out),
            _ => Err(NOT_SUPPORTED),
        }
    }

    fn now(&self) -> u32 {
        self.clock.as_ref().and_then(Clock::now).map_or(0, |now| now.seconds)
    }
    fn session(&mut self) -> Done<&mut Session> {
        let id = self.last.session;
        self.sessions.iter_mut().find(|session| session.id == id).ok_or(USER_SESSION_DELETED)
    }
    fn place(&mut self) -> Done<Place> {
        let tree = self.last.tree;
        self.session()?.trees.iter().find(|(id, _)| *id == tree).map(|(_, place)| place.clone()).ok_or(NETWORK_NAME_DELETED)
    }
    fn disk(&mut self) -> Done<Disk> {
        match self.place()? {
            Place::Disk(disk) => Ok(disk),
            Place::Pipes => Err(INVALID_DEVICE_REQUEST),
        }
    }
    /// Открытый файл, номер которого стоит в команде.
    fn open_at(&mut self, b: &[u8], at: usize) -> Done<(u64, &mut Open)> {
        let (mut id, second) = (u64_at(b, at)?, u64_at(b, at + 8)?);
        if (id, second) == (u64::MAX, u64::MAX) {
            id = self.last.open?; // «тот, что открыт прошлой командой пачки»; не открылся — та же ошибка
        } else if id != second {
            return Err(FILE_CLOSED);
        }
        let session = self.last.session;
        let open = self.opens.get_mut(&id).filter(|open| open.session == session).ok_or(FILE_CLOSED)?;
        self.last.open = Ok(id);
        Ok((id, open))
    }
    fn file_at(&mut self, b: &[u8], at: usize, access: u32) -> Done<(u64, Arc<Node>)> {
        let (id, open) = self.open_at(b, at)?;
        match &open.what {
            What::File(node) if open.access & access != 0 => Ok((id, node.clone())),
            What::File(_) => Err(ACCESS_DENIED),
            What::Pipe(_) => Err(INVALID_DEVICE_REQUEST),
        }
    }
    /// Рассказать виджету передачи, что прошёл ещё кусок файла.
    fn moved(&mut self, file: u64, comes: bool, name: &str, total: u64, bytes: usize) {
        let before = self.carried.get(&file).copied().unwrap_or(0);
        self.carried.insert(file, before + bytes as u64);
        self.moving.moved(&self.guest.net, self.guest.from, Part { file, comes, name, total, before, bytes: bytes as u64 });
    }
    fn drop_opens(&mut self, which: impl Fn(&Open) -> bool, whole: bool) {
        let gone: Vec<u64> = self.opens.iter().filter(|(_, open)| which(open)).map(|(&id, _)| id).collect();
        for id in gone {
            let _ = self.end(id, whole);
        }
    }
    fn end(&mut self, id: u64, whole: bool) -> Done {
        let Some(open) = self.opens.remove(&id) else { return Err(FILE_CLOSED) };
        self.carried.remove(&id);
        self.moving.over(id, if whole { NET_FLOW_DONE } else { NET_FLOW_BROKEN });
        if let Some(watch) = &open.watch {
            watch.end();
        }
        match &open.what {
            What::File(node) => tree::close(self.guest.files, node, id, open.delete, whole),
            What::Pipe(_) => Ok(()),
        }
    }
    fn later(&mut self, header: &Header) -> Later {
        let session = self.last.session;
        let signer = self.session().ok().filter(|session| session.strict || header.flags & SIGNED != 0).and_then(|session| session.signer.clone());
        Later { guest: self.guest.clone(), command: header.command, message: header.message, id: next_number(), session, signer }
    }

    // ---- Знакомство ----

    /// Клиент начал со старого SMB1 и перечислил, что понимает. Отвечаем уже по-новому.
    fn old_hello(&mut self, input: &[u8], out: &mut Vec<u8>) -> Talk {
        let has = |name: &[u8]| input.windows(name.len()).any(|part| part == name);
        let dialect = if has(b"SMB 2.???") {
            0x02FF
        } else if has(b"SMB 2.002") {
            0x0202
        } else {
            return Err(nonsense("the client knows only SMB1"));
        };
        if self.dialect != 0 {
            return Err(nonsense("a second greeting"));
        }
        self.dialect = dialect;
        out.extend_from_slice(b"\xFESMB\x40\0\0\0");
        out.zeros(6);
        out.p16(1);
        out.p32(RESPONSE);
        out.zeros(44);
        self.hello(out, 0);
        Ok(())
    }
    fn hello(&self, out: &mut Vec<u8>, contexts: u16) {
        let start = out.len() - 64;
        let token = hello();
        let (large, now) = (self.dialect != 0x0202, self.now());
        let largest = if large { LARGEST } else { 65536 };
        out.p16(65);
        out.p16(1); // подписывать умеем
        out.p16(self.dialect);
        out.p16(contexts);
        out.extend_from_slice(&server_number());
        out.p32(self.abilities());
        out.p32(largest); // MaxTransactSize
        out.p32(largest); // MaxReadSize
        out.p32(WRITE_SIZE); // MaxWriteSize
        out.p64(if now == 0 { 0 } else { filetime(now) });
        out.p64(0);
        out.p16(128);
        out.p16(token.len() as u16);
        out.p32(0);
        out.extend_from_slice(&token);
        if contexts > 0 {
            out.align(start, 8);
            let at = (out.len() - start) as u32;
            out.set32(start + 124, at);
        }
    }
    /// Большие сообщения (LARGE_MTU) — всё, что обещаем.
    fn abilities(&self) -> u32 {
        if matches!(self.dialect, 0x0202 | 0x02FF) { 0 } else { 4 }
    }

    fn negotiate(&mut self, m: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        let b = &m[64..];
        let count = usize::from(u16_at(b, 2)?);
        let theirs = part(b, 36, 2 * count)?;
        let known =
            theirs.as_chunks().0.iter().map(|&pair| u16::from_le_bytes(pair)).filter(|dialect| matches!(dialect, 0x0202 | 0x0210 | 0x0300 | 0x0302 | 0x0311));
        self.dialect = known.max().ok_or(NOT_SUPPORTED)?;
        self.client = [part(b, 8, 20)?, part(b, 4, 2)?, theirs].concat(); // возможности, номер клиента, режим подписи, версии
        self.aes = self.dialect >= 0x0300;
        if self.dialect != 0x0311 {
            self.hello(out, 0);
            return Ok(Ready(SUCCESS));
        }
        let mut contexts = Vec::new();
        let mut salt = [0; 32];
        os::random(&mut salt).map_err(status_of)?;
        contexts.push((1u16, [&[1, 0, 32, 0, 1, 0][..], &salt].concat())); // хеш начала разговора — SHA-512
        let (mut at, count) = (u32_at(b, 28)? as usize, u16_at(b, 32)?);
        for _ in 0..count {
            let (kind, size) = (u16_at(m, at)?, usize::from(u16_at(m, at + 2)?));
            let data = part(m, at + 8, size)?;
            match kind {
                2 => contexts.push((2, [1, 0, 0, 0].into())), // шифрование: ни одного из предложенных
                8 => {
                    let offered = part(data, 2, 2 * usize::from(u16_at(data, 0)?))?;
                    let has = |way: u16| offered.as_chunks().0.contains(&way.to_le_bytes());
                    // SHA-256 здесь вдвое быстрее AES. Нет ни того, ни другого — остаётся AES-CMAC, он обязателен для всех.
                    self.aes = !has(0);
                    contexts.push((8, [1, 0, u8::from(self.aes), 0].into()));
                }
                _ => {}
            }
            at = (at + 8 + size).next_multiple_of(8);
        }
        self.hello(out, contexts.len() as u16);
        let start = out.len();
        for (kind, data) in contexts {
            out.align(start, 8);
            out.p16(kind);
            out.p16(data.len() as u16);
            out.p32(0);
            out.extend_from_slice(&data);
        }
        self.hash = sha512(&[&self.hash, m]);
        self.then = Then::HashConnection;
        Ok(Ready(SUCCESS))
    }

    fn session_setup(&mut self, header: &Header, m: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        let b = &m[64..];
        if part(b, 2, 1)?[0] & 1 != 0 {
            return Err(REQUEST_NOT_ACCEPTED); // второе соединение того же сеанса: у нас одно
        }
        let token = part(m, u16_at(b, 12)?.into(), u16_at(b, 14)?.into())?;
        let strict = part(b, 3, 1)?[0] & 2 != 0;
        let previous = u64_at(b, 16)?;
        if header.session == 0 {
            if self.sessions.len() >= 8 {
                return Err(INSUFFICIENT_RESOURCES);
            }
            let id = next_number();
            self.sessions.push(Session { id, login: Some(Login::default()), hash: self.hash, signer: None, strict, trees: Vec::new() });
            self.last.session = id;
        }
        let (account, name, now) = (self.guest.account.clone(), self.name.clone(), self.now());
        let (dialect, aes) = (self.dialect, self.aes);
        let session = self.session()?;
        let id = session.id;
        if dialect == 0x0311 && session.signer.is_none() {
            session.hash = sha512(&[&session.hash, m]);
        }
        let step = session.login.get_or_insert_default().step(token, &account, &name, if now == 0 { 0 } else { filetime(now) });
        let answer = |out: &mut Vec<u8>, token: &[u8]| {
            out.p16(9);
            out.p16(0);
            out.p16(72);
            out.p16(token.len() as u16);
            out.extend_from_slice(token);
        };
        match step {
            Step::More(token) => {
                answer(out, &token);
                if dialect == 0x0311 && session.signer.is_none() {
                    self.then = Then::HashSession(id);
                }
                Ok(Ready(MORE_PROCESSING_REQUIRED))
            }
            Step::Inside(token, key) => {
                answer(out, &token);
                session.login = None;
                if session.signer.is_none() {
                    // Входят заново — ключи остаются прежними.
                    let key = match dialect {
                        0x0202 | 0x0210 => key,
                        0x0311 => derive(&key, b"SMBSigningKey\0", &session.hash),
                        _ => derive(&key, b"SMB2AESCMAC\0", b"SmbSign\0"),
                    };
                    (session.signer, session.strict) = (Some(Signer { key, aes }), strict);
                    PEOPLE.lock().push((id, self.guest.clone()));
                }
                self.guest.enter();
                if previous != 0 && previous != id {
                    self.replace(previous);
                }
                Ok(Ready(SUCCESS))
            }
            Step::Wrong | Step::Bad => {
                let wrong = matches!(step, Step::Wrong);
                self.sessions.retain(|session| session.id != id);
                self.drop_opens(|open| open.session == id, false);
                PEOPLE.lock().retain(|(other, _)| *other != id);
                if wrong {
                    os::sleep(self.guest.guard.failed(self.guest.from));
                }
                Err(if wrong { LOGON_FAILURE } else { INVALID_PARAMETER })
            }
        }
    }
    /// Клиент вернулся после обрыва. Прежнее соединение ещё держит его файлы: закрыть и дождаться, пока отпустит.
    fn replace(&mut self, previous: u64) {
        let old = PEOPLE.lock().iter().find(|(id, _)| *id == previous).map(|(_, guest)| guest.clone());
        let Some(old) = old else { return };
        if Arc::ptr_eq(&old, self.guest) {
            self.drop_opens(|open| open.session == previous, false);
            self.sessions.retain(|session| session.id != previous);
            PEOPLE.lock().retain(|(id, _)| *id != previous);
            return;
        }
        old.socket.close();
        for _ in 0..100 {
            if !PEOPLE.lock().iter().any(|(id, _)| *id == previous) {
                break;
            }
            os::sleep(Duration::from_millis(50));
        }
    }

    /// Что отдаём по сети. Дисков библиотеки (`/media`, `/pictures`…) здесь нет: это не диски, а результат поиска, и положить туда файл
    /// нельзя. То, что в ней нашлось, лежит на дисках, которые по сети видны целиком.
    fn disks(&self) -> Vec<Disk> {
        let found = self.guest.files.disks().unwrap_or_default().into_iter();
        found
            .map(|v| {
                let system = is_system(&v.name);
                Disk { read_only: v.read_only || system, name: v.name, label: v.label, system: v.system, listed: !system || system_shown() }
            })
            .collect()
    }
    fn tree_connect(&mut self, m: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        let path = text(part(m, u16_at(m, 64 + 4)?.into(), u16_at(m, 64 + 6)?.into())?)?;
        let name = path.rsplit('\\').next().unwrap_or("").to_lowercase();
        let place = if name == "ipc$" { Place::Pipes } else { Place::Disk(self.disks().into_iter().find(|disk| disk.name == name).ok_or(BAD_NETWORK_NAME)?) };
        let (kind, access) = match &place {
            Place::Pipes => (2, EVERYTHING),
            Place::Disk(disk) => (1, disk.access()),
        };
        let id = self.next_tree;
        let session = self.session()?;
        if session.trees.len() >= 32 {
            return Err(INSUFFICIENT_RESOURCES);
        }
        session.trees.push((id, place));
        self.next_tree += 1;
        self.last.tree = id;
        out.p16(16);
        out.p16(kind);
        out.p32(0); // клиент может держать у себя копии файлов, которые открыл
        out.p32(0);
        out.p32(access);
        Ok(Ready(SUCCESS))
    }

    // ---- Открыть и закрыть ----

    fn create(&mut self, m: &[u8], out: &mut Vec<u8>) -> Done<u64> {
        let b = &m[64..];
        let name = text(part(m, u16_at(b, 44)?.into(), u16_at(b, 46)?.into())?)?;
        let (asked, share, disposition, options) = (u32_at(b, 24)?, u32_at(b, 32)?, u32_at(b, 36)?, u32_at(b, 40)?);
        if self.opens.len() >= FILES {
            return Err(TOO_MANY_OPENED_FILES);
        }
        let place = self.place()?;
        let (id, session, tree) = (next_number(), self.last.session, self.last.tree);
        let mut open = Open { what: What::Pipe(Pipe::default()), session, tree, access: EVERYTHING, delete: false, listing: None, watch: None };
        let start = out.len() - 64;
        let disk = match place {
            Place::Disk(disk) => disk,
            Place::Pipes if name.trim_start_matches('\\').eq_ignore_ascii_case("srvsvc") => {
                out.p16(89);
                out.p16(0);
                out.p32(tree::OPENED);
                out.zeros(48);
                out.p32(0x80);
                out.p32(0);
                out.p64(id);
                out.p64(id);
                out.zeros(9);
                self.opens.insert(id, open);
                return Ok(id);
            }
            Place::Pipes => return Err(OBJECT_NAME_NOT_FOUND),
        };
        let path = path_of(&disk, &name)?;
        // Права: общие слова («читать», «писать») заменить точными.
        const GENERAL: [(u32, u32); 4] = [(0x8000_0000, 0x12_0089), (0x4000_0000, 0x12_0116), (0x2000_0000, 0x12_00A0), (0x1000_0000, EVERYTHING)];
        let mut access = GENERAL.iter().filter(|(bit, _)| asked & bit != 0).fold(asked & 0x01FF_FFFF, |all, (_, exact)| all | exact);
        if access & 0x100_0000 != 0 {
            return Err(PRIVILEGE_NOT_HELD); // журнал безопасности
        }
        if access & CHANGES != 0 && disk.access() == ONLY_READ {
            return Err(ACCESS_DENIED);
        }
        let delete = options & 0x1000 != 0;
        if disposition > 5 || options & 0x41 == 0x41 || delete && access & DELETE == 0 && asked & 0x200_0000 == 0 {
            return Err(INVALID_PARAMETER);
        }
        let wanted = Wanted {
            path: &path,
            id,
            access,
            share,
            disposition,
            folder: match options & 0x41 {
                0 => None,
                folder => Some(folder == 1),
            },
            marks: info::marks(u32_at(b, 28)?),
            delete_on_close: delete,
        };
        let (node, action) = tree::open(self.guest.files, &wanted, self.now())?;
        if asked & 0x200_0000 != 0 {
            access |= disk.access(); // «всё, что можно»: настоящий файл для записи откроется с первой записью
        }
        let info = node.info();
        (open.what, open.access, open.delete) = (What::File(node), access, delete);
        self.opens.insert(id, open);
        out.p16(89);
        out.p16(0); // кешировать файл в одиночку (oplock) не разрешаем
        out.p32(action);
        info::summary(out, &info);
        out.p32(0);
        out.p64(id);
        out.p64(id);
        out.p32(0);
        out.p32(0);
        self.answer_contexts(m, out, start, &disk, &path);
        if out.len() == start + 64 + 88 {
            out.push(0);
        }
        Ok(id)
    }
    /// Попутные вопросы к CREATE: «что мне здесь можно» и «какой у файла номер».
    fn answer_contexts(&self, m: &[u8], out: &mut Vec<u8>, start: usize, disk: &Disk, path: &str) {
        let Ok(mut at) = u32_at(m, 64 + 48).map(|at| at as usize) else { return };
        let mut previous = 0;
        while at != 0 {
            let (Ok(next), Ok(name_at), Ok(4)) = (u32_at(m, at), u16_at(m, at + 4), u16_at(m, at + 6)) else { break };
            let data: Vec<u8> = match part(m, at + usize::from(name_at), 4) {
                Ok(b"MxAc") => [[0; 4], disk.access().to_le_bytes()].concat(),
                Ok(b"QFid") => {
                    let mut data = Vec::new();
                    data.p64(info::number_of(path));
                    data.p64(info::serial(disk).into());
                    data.zeros(16);
                    data
                }
                _ => Vec::new(),
            };
            if !data.is_empty() {
                out.align(start, 8);
                let here = out.len();
                if previous == 0 {
                    out.set32(start + 64 + 80, (here - start) as u32);
                } else {
                    out.set32(previous, (here - previous) as u32);
                }
                previous = here;
                out.p32(0);
                out.p16(16);
                out.p16(4);
                out.p16(0);
                out.p16(24);
                out.p32(data.len() as u32);
                out.extend_from_slice(&m[at + usize::from(name_at)..][..4]);
                out.p32(0);
                out.extend_from_slice(&data);
                let size = out.len() - u32_at(out, start + 64 + 80).unwrap_or(0) as usize - start;
                out.set32(start + 64 + 84, size as u32);
            }
            // Следующий вопрос лежит дальше в том же сообщении и начинается с числа, кратного восьми (MS-SMB2 2.2.13.2). Иначе гость завёл бы нас в круг.
            match (next as usize).checked_add(at) {
                Some(further) if next != 0 && next.is_multiple_of(8) && further < m.len() => at = further,
                _ => break,
            }
        }
    }

    fn close(&mut self, b: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        let after = u16_at(b, 2)? & 1 != 0;
        let (id, open) = self.open_at(b, 8)?;
        let info = match &open.what {
            What::File(node) if after => Some(node.info()),
            _ => None,
        };
        self.end(id, true)?;
        out.p16(60);
        out.p16(info.is_some().into());
        out.p32(0);
        match info {
            Some(info) => info::summary(out, &info),
            None => out.zeros(52),
        }
        Ok(Ready(SUCCESS))
    }

    // ---- Данные ----

    fn read(&mut self, b: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        let (size, at, least) = (u32_at(b, 4)?, u64_at(b, 8)?, u32_at(b, 32)?);
        if size > LARGEST {
            return Err(INVALID_PARAMETER);
        }
        let files = self.guest.files;
        let (id, open) = self.open_at(b, 16)?;
        let begin = out.len();
        out.p16(17);
        out.p16(80); // данные — сразу за этими полями
        out.zeros(12);
        let mut status = SUCCESS;
        let mut moved = None;
        let got = match &mut open.what {
            What::Pipe(pipe) => {
                let (part, all) = pipe.read(size as usize)?;
                out.extend_from_slice(&part);
                if !all {
                    status = BUFFER_OVERFLOW;
                }
                part.len()
            }
            What::File(node) if node.folder => return Err(INVALID_DEVICE_REQUEST),
            What::File(_) if open.access & (READ_DATA | EXECUTE) == 0 => return Err(ACCESS_DENIED),
            What::File(node) => {
                out.zeros(size as usize);
                let got = node.read(files, id, at, &mut out[begin + 16..])?;
                out.truncate(begin + 16 + got);
                if got < least as usize {
                    return Err(END_OF_FILE);
                }
                moved = Some((id, node.title(false)));
                got
            }
        };
        if let Some((id, (name, size))) = moved {
            self.moved(id, false, &name, size, got);
        }
        out.set32(begin + 4, got as u32);
        if got == 0 {
            out.push(0);
        }
        Ok(Ready(status))
    }

    fn write(&mut self, m: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        let b = &m[64..];
        let data = part(m, u16_at(b, 2)?.into(), u32_at(b, 4)? as usize)?;
        let at = u64_at(b, 8)?;
        let (files, now) = (self.guest.files, self.now());
        let limit = match self.place()? {
            Place::Disk(disk) => disk.file_limit(),
            Place::Pipes => u64::MAX,
        };
        if !matches!(self.open_at(b, 16)?.1.what, What::Pipe(_)) {
            let (id, node) = self.file_at(b, 16, WRITE_DATA | APPEND)?;
            if at.checked_add(data.len() as u64).is_none_or(|end| end > limit) {
                return Err(FILE_TOO_LARGE);
            }
            if !data.is_empty() {
                node.write(files, id, at, data, now)?;
                let (name, size) = node.title(true);
                self.moved(id, true, &name, size, data.len());
            }
        } else {
            let (disks, name) = (self.disks(), self.name.clone());
            if let What::Pipe(pipe) = &mut self.open_at(b, 16)?.1.what {
                pipe.write(data, &disks, &name)?;
            }
        }
        out.p16(17);
        out.p16(0);
        out.p32(data.len() as u32);
        out.zeros(9);
        Ok(Ready(SUCCESS))
    }

    fn lock(&mut self, header: &Header, b: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        let (id, node) = self.file_at(b, 8, READ_DATA | WRITE_DATA | APPEND | EXECUTE)?;
        let count = usize::from(u16_at(b, 2)?);
        let mut places = Vec::new();
        let mut flags = 0;
        for i in 0..count {
            let at = 24 + 24 * i;
            flags = u32_at(b, at + 16)?;
            places.push((u64_at(b, at)?, u64_at(b, at + 8)?, flags & 2 != 0));
        }
        if places.is_empty() {
            return Err(INVALID_PARAMETER);
        }
        if flags & 4 != 0 {
            for (from, size, _) in places {
                node.unlock(id, from, size)?;
            }
        } else if let Err(busy) = node.lock(id, &places) {
            if flags & 0x10 != 0 {
                return Err(busy); // «не ждать»
            }
            let later = self.later(header);
            later.promise()?;
            node.lock_later(id, &places, later);
            return Ok(Silent);
        }
        out.p32(4);
        Ok(Ready(SUCCESS))
    }

    // ---- Папки ----

    fn list(&mut self, m: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        let b = &m[64..];
        let (class, flags) = (part(b, 2, 1)?[0], part(b, 3, 1)?[0]);
        let mask = text(part(m, u16_at(b, 24)?.into(), u16_at(b, 26)?.into())?)?;
        let room = u32_at(b, 28)?;
        let files = self.guest.files;
        let (_, open) = self.open_at(b, 8)?;
        let What::File(node) = &open.what else { return Err(INVALID_PARAMETER) };
        if !node.folder || room > LARGEST {
            return Err(INVALID_PARAMETER);
        }
        if !info::lists(class) {
            return Err(INVALID_INFO_CLASS);
        }
        if open.access & READ_DATA == 0 {
            return Err(ACCESS_DENIED);
        }
        let path = node.path();
        let first = open.listing.is_none() || flags & 0x11 != 0; // начать заново
        if first {
            // Маску клиент называет один раз; «<», «>» и «"» — это «*», «?» и «.» из времён DOS.
            let mask: String = mask
                .chars()
                .map(|c| match c {
                    '<' => '*',
                    '>' => '?',
                    '"' => '.',
                    _ => c,
                })
                .collect();
            let mask = if mask.is_empty() || mask == "*.*" { "*".into() } else { mask };
            let mut items = tree::list(files, &path)?;
            if mask == "*" {
                let own = node.info();
                items.splice(0..0, [(".".into(), own.clone()), ("..".into(), own)]);
            }
            open.listing = Some(Listing { items, next: 0, mask });
        }
        let Some(listing) = &mut open.listing else { return Err(UNEXPECTED_IO_ERROR) };
        let begin = out.len();
        out.p16(9);
        out.p16(72);
        out.p32(0);
        let data = out.len();
        let mut last = None;
        while let Some((name, info)) = listing.items.get(listing.next) {
            if listing.mask == "*" || fits(&listing.mask, name) {
                let end = out.len();
                out.align(data, 8);
                let here = out.len();
                info::entry(out, class, name, info, info::number_of(&format!("{path}/{name}")));
                if out.len() - data > room as usize {
                    out.truncate(end);
                    if last.is_none() {
                        return Err(INFO_LENGTH_MISMATCH); // не лезет даже одна
                    }
                    break;
                }
                if let Some(last) = last.replace(here) {
                    out.set32(last, (here - last) as u32);
                }
            }
            listing.next += 1;
            if flags & 2 != 0 && last.is_some() {
                break; // просили одну
            }
        }
        if last.is_none() {
            return Err(if first { NO_SUCH_FILE } else { NO_MORE_FILES });
        }
        let size = (out.len() - data) as u32;
        out.set32(begin + 4, size);
        Ok(Ready(SUCCESS))
    }

    fn watch(&mut self, header: &Header, b: &[u8]) -> Done<Outcome> {
        let (deep, room, filter) = (u16_at(b, 2)? & 1 != 0, u32_at(b, 4)?, u32_at(b, 24)?);
        if room > LARGEST {
            return Err(INVALID_PARAMETER);
        }
        let (id, node) = self.file_at(b, 8, READ_DATA)?;
        if !node.folder {
            return Err(INVALID_PARAMETER);
        }
        if tree::doomed(&node) {
            return Err(DELETE_PENDING);
        }
        let later = self.later(header);
        let Some(open) = self.opens.get_mut(&id) else { return Err(FILE_CLOSED) };
        let watch = open.watch.get_or_insert_with(|| Watch::new(node, deep, filter)).clone();
        // Обещание должно уйти раньше ответа, а ответ может быть готов сразу.
        later.promise()?;
        watch.ask(later, room as usize);
        Ok(Silent)
    }

    // ---- Сведения ----

    fn query(&mut self, m: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        let b = &m[64..];
        let (kind, class, room) = (part(b, 2, 1)?[0], part(b, 3, 1)?[0], u32_at(b, 4)? as usize);
        let place = self.place()?;
        let files = self.guest.files;
        let (_, open) = self.open_at(b, 24)?;
        let access = open.access;
        let (mut data, least) = match (&open.what, kind) {
            (What::Pipe(_), 1) => {
                let info = Info { folder: false, link: false, marks: 0, size: 0, modified: 0 };
                info::file(class, &About { info: &info, name: "\\srvsvc", number: 0, access, doomed: false })?
            }
            (What::File(node), 1) => {
                let path = node.path();
                let name = path.match_indices('/').nth(1).map_or("\\".into(), |(at, _)| path[at..].replace('/', "\\"));
                let node = node.clone();
                info::file(class, &About { info: &node.info(), name: &name, number: info::number_of(&path), access, doomed: tree::doomed(&node) })?
            }
            (What::File(_), 2) => {
                let Place::Disk(disk) = &place else { return Err(INVALID_DEVICE_REQUEST) };
                info::volume(class, disk, || files.space(&format!("/{}", disk.name)).map_err(status_of))?
            }
            _ => return Err(NOT_SUPPORTED), // права доступа и доли места на FAT хранить негде
        };
        if room < least {
            return Err(INFO_LENGTH_MISMATCH);
        }
        let status = if data.len() > room { BUFFER_OVERFLOW } else { SUCCESS };
        data.truncate(room);
        out.p16(9);
        out.p16(72);
        out.p32(data.len() as u32);
        out.extend_from_slice(&data);
        if data.is_empty() {
            out.push(0);
        }
        Ok(Ready(status))
    }

    fn set(&mut self, m: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        let b = &m[64..];
        let (kind, class) = (part(b, 2, 1)?[0], part(b, 3, 1)?[0]);
        let data = part(m, u16_at(b, 8)?.into(), u32_at(b, 4)? as usize)?;
        if kind != 1 {
            return Err(NOT_SUPPORTED);
        }
        let disk = self.disk()?;
        let (files, now) = (self.guest.files, self.now());
        match class {
            4 => {
                let (_, node) = self.file_at(b, 16, 0x100)?;
                let attributes = u32_at(data, 32)?;
                let marks = (attributes != 0).then(|| info::marks(attributes));
                let modified = seconds(u64_at(data, 16)?);
                if marks.is_some() || modified.is_some() {
                    node.set(files, modified, marks)?;
                    let path = node.path();
                    watch::tell(&[(watch::MODIFIED, &path, node.folder)]);
                }
            }
            10 => {
                let (_, node) = self.file_at(b, 16, DELETE)?;
                let name = text(part(data, 20, u32_at(data, 16)? as usize)?)?;
                if u64_at(data, 8)? != 0 {
                    return Err(INVALID_PARAMETER);
                }
                tree::rename(files, &node, &path_of(&disk, &name)?, data[0] != 0)?;
            }
            13 => {
                let (_, node) = self.file_at(b, 16, DELETE)?;
                tree::doom(files, &node, part(data, 0, 1)?[0] != 0)?;
            }
            14 | 16 => {
                self.open_at(b, 16)?;
            } // место чтения и режим сервер не хранит
            19 | 20 => {
                let (_, node) = self.file_at(b, 16, WRITE_DATA | APPEND)?;
                let size = u64_at(data, 0)?;
                if size > disk.file_limit() {
                    return Err(FILE_TOO_LARGE);
                }
                // 19 — сколько места занять. Больше размера — обещание, меньше — файл обрезается.
                if class == 20 || size < node.info().size {
                    node.resize(files, size, now)?;
                }
            }
            _ => return Err(INVALID_INFO_CLASS),
        }
        out.p16(2);
        Ok(Ready(SUCCESS))
    }

    // ---- Прочие вопросы ----

    fn ioctl(&mut self, header: &Header, m: &[u8], out: &mut Vec<u8>) -> Done<Outcome> {
        let b = &m[64..];
        let (code, room) = (u32_at(b, 4)?, u32_at(b, 44)? as usize);
        let input = part(m, u32_at(b, 24)? as usize, u32_at(b, 28)? as usize)?;
        let mut status = SUCCESS;
        let result = match code {
            0x0014_0204 => {
                // Под подписью: то ли я сказал в начале, что ты слышал? Нет — кто-то вмешался, и говорить не о чем.
                if !self.same_client(input) {
                    os::warn!("{}: the greeting was changed on the way, disconnected", self.guest.from);
                    self.guest.socket.close();
                    return Ok(Silent);
                }
                let mut data = Vec::new();
                data.p32(self.abilities());
                data.extend_from_slice(&server_number());
                data.p16(1);
                data.p16(self.dialect);
                data
            }
            0x0011_C017 => {
                let (disks, name) = (self.disks(), self.name.clone());
                let What::Pipe(pipe) = &mut self.open_at(b, 8)?.1.what else { return Err(INVALID_DEVICE_REQUEST) };
                pipe.write(input, &disks, &name)?;
                let (data, all) = pipe.read(room)?;
                if !all {
                    status = BUFFER_OVERFLOW;
                }
                data
            }
            0x0006_0194 | 0x0006_01B0 => return Err(FS_DRIVER_REQUIRED), // распределённых папок (DFS) нет
            0x0014_0078 => {
                // Пропуск: по нему другой команде разрешат копировать из этого файла.
                let (id, _) = self.file_at(b, 8, READ_DATA | EXECUTE)?;
                let mut data = Vec::new();
                data.p64(id);
                data.zeros(20);
                data
            }
            0x0014_40F2 | 0x0014_80F2 => return self.copy(header, b, input),
            _ => return Err(INVALID_DEVICE_REQUEST),
        };
        if result.len() > room {
            return Err(INVALID_PARAMETER);
        }
        copy_reply(out, code, part(b, 8, 16)?, &result);
        Ok(Ready(status))
    }
    fn same_client(&self, input: &[u8]) -> bool {
        // Во втором вопросе после номера и режима идёт ещё число версий.
        input.len() >= 24 && input[..22] == self.client[..22] && input[24..] == self.client[22..]
    }

    /// Копировать внутри сервера: Проводник просит об этом сам, когда и откуда, и куда — здесь. По сети данные не идут.
    fn copy(&mut self, header: &Header, b: &[u8], input: &[u8]) -> Done<Outcome> {
        const CHUNKS: u32 = 256;
        const CHUNK: u32 = 1 << 20;
        const TOTAL: u64 = 16 << 20;
        let (files, now, limit) = (self.guest.files, self.now(), self.disk()?.file_limit());
        let (to_id, to) = self.file_at(b, 8, WRITE_DATA | APPEND)?;
        let from_id = u64_at(input, 0)?;
        let session = self.last.session;
        let from = match self.opens.get(&from_id).filter(|open| open.session == session && open.access & (READ_DATA | EXECUTE) != 0) {
            Some(Open { what: What::File(node), .. }) if !node.folder => node.clone(),
            _ => return Err(OBJECT_NAME_NOT_FOUND),
        };
        let count = u32_at(input, 24)?;
        let mut chunks = Vec::new();
        for i in 0..count.min(CHUNKS) as usize {
            let at = 32 + 24 * i;
            chunks.push((u64_at(input, at)?, u64_at(input, at + 8)?, u32_at(input, at + 16)?));
        }
        let target = part(b, 8, 16)?;
        let reply = |done: [u32; 3]| {
            let mut body = Vec::new();
            copy_reply(&mut body, u32_at(b, 4).unwrap_or(0), target, &done.map(u32::to_le_bytes).concat());
            body
        };
        let mut later = Some(self.later(header));
        if let Some(later) = &later {
            later.promise()?; // копировать может быть долго: пусть клиент знает, что его услышали
        }
        let mut finish = |status, done| {
            if let Some(later) = later.take() {
                later.answer(status, &reply(done));
            }
            Ok(Silent)
        };
        let total: u64 = chunks.iter().map(|chunk| u64::from(chunk.2)).sum();
        if count > CHUNKS || total > TOTAL || chunks.iter().any(|chunk| chunk.2 > CHUNK || chunk.2 == 0) {
            return finish(INVALID_PARAMETER, [CHUNKS, CHUNK, TOTAL as u32]); // слишком много: вот сколько можно
        }
        let mut buffer = vec![0; 64 * 1024];
        let mut copied = 0;
        for (i, &(source, target, size)) in chunks.iter().enumerate() {
            let mut done = 0;
            while done < size {
                let step = (size - done).min(buffer.len() as u32) as usize;
                let place = target.saturating_add(done.into());
                let moved = from.read(files, from_id, source.saturating_add(done.into()), &mut buffer[..step]).and_then(|got| {
                    if got < step {
                        return Err(INVALID_PARAMETER); // просили больше, чем есть в файле
                    }
                    if place.checked_add(got as u64).is_none_or(|end| end > limit) {
                        return Err(FILE_TOO_LARGE);
                    }
                    to.write(files, to_id, place, &buffer[..got], now)
                });
                if let Err(status) = moved {
                    return finish(status, [i as u32, done, copied]);
                }
                done += step as u32;
                copied += step as u32;
            }
        }
        finish(SUCCESS, [chunks.len() as u32, 0, copied])
    }
}

/// Ответ на IOCTL.
fn copy_reply(out: &mut Vec<u8>, code: u32, file: &[u8], data: &[u8]) {
    out.p16(49);
    out.p16(0);
    out.p32(code);
    out.extend_from_slice(file);
    out.p32(112);
    out.p32(0);
    out.p32(112);
    out.p32(data.len() as u32);
    out.p64(0);
    out.extend_from_slice(data);
    if data.is_empty() {
        out.push(0);
    }
}

/// «ИГРЫ\file.trd» на диске evo → «/evo/ИГРЫ/file.trd».
fn path_of(disk: &Disk, name: &str) -> Done<String> {
    let name = name.strip_suffix("::$DATA").unwrap_or(name); // так зовут сам файл, когда хотят быть точными
    let mut path = format!("/{}", disk.name);
    for word in name.split('\\').filter(|word| !word.is_empty()) {
        // Точки и пробелы в конце FAT не хранит: «имя.» и «имя» — один файл.
        let word = word.trim_end_matches([' ', '.']);
        if word.is_empty() || word.contains(['/', ':', '*', '?', '"', '<', '>', '|']) || word.chars().any(|c| c < ' ') {
            return Err(OBJECT_NAME_INVALID);
        }
        path.push('/');
        path.push_str(word);
    }
    if path.len() > 1000 { Err(OBJECT_NAME_INVALID) } else { Ok(path) }
}
