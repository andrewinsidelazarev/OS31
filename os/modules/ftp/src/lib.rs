//! Служба ftp: файлы всех дисков ОС по протоколу FTP (RFC 959, 2389, 2428, 3659).
//!
//! Корень «/» — список томов, дальше — то же, что в `files`. Диск самой ОС, `/sys`, только читается.
//!
//! УСТРОЙСТВО. Соединений у FTP два: по управляющему идут команды и ответы, для каждой передачи файла или списка
//! открывается ещё одно. Здесь — разговор и команды, в `transfer.rs` — передача, в `names.rs` — кодировка имён.
//!
//! ЧЕГО НЕТ: шифрования. Имя и пароль FTP передаёт открытым текстом — так устроен сам протокол. Служба для местной сети.
#![no_std]
use core::time::Duration;
use names::Names;
use os::{
    Error, Result,
    abi::OS_TITLE,
    alloc::{format, string::String, vec::Vec},
    files::Info,
    time::{Clock, Date},
};

#[path = "../../common/moving.rs"]
mod moving;
mod names;
#[path = "../../common/share.rs"]
mod share;
mod transfer;

os::program!(main);

static RULES: share::Rules = share::Rules {
    name: "ftp",
    interface: "share.ftp",
    port: 21,
    guests: 10,
    stack: 16 * 1024,
    talk: |guest| Session::new(guest).run(),
    crowded: |socket| {
        let _ = socket.send(b"421 Too many connections\r\n", Duration::ZERO);
    },
    open: |_| {},
};

fn main() -> Result {
    share::serve(&RULES)
}

const IDLE: Duration = Duration::from_secs(300);
const LOGIN: Duration = Duration::from_secs(60);
const SPEAK: Duration = Duration::from_secs(20);
const LINE: usize = 2048; // путь ОС — до 1024 байтов, а «я» в кодировке 1251 telnet удваивает

/// Почему разговор закончен.
struct Over;
type Talk<T = ()> = core::result::Result<T, Over>;
impl From<Error> for Over {
    fn from(_: Error) -> Over {
        Over
    }
}

pub struct Session<'a> {
    guest: &'a share::Guest,
    /// Что сейчас передаём — для виджета на экране.
    moving: moving::Moving,
    input: Vec<u8>,
    names: Names,
    user: String,
    inside: bool,
    mistakes: u32,
    /// Текущая папка: `/` или `/evo/GAMES`, без черты в конце.
    folder: String,
    data: transfer::Way,
    /// Откуда продолжить передачу (REST).
    from: u64,
    /// Что переименовать (RNFR).
    old: Option<String>,
    clock: Option<Clock>,
}

impl<'a> Session<'a> {
    fn new(guest: &'a share::Guest) -> Self {
        let (input, names, user, folder) = (Vec::new(), Names::default(), String::new(), "/".into());
        Session {
            guest,
            moving: moving::Moving::default(),
            input,
            names,
            user,
            inside: false,
            mistakes: 0,
            folder,
            data: transfer::Way::None,
            from: 0,
            old: None,
            clock: Clock::open().ok(),
        }
    }

    fn run(mut self) {
        let _ = self.talk(); // Over — клиент ушёл или пора прощаться
    }
    fn talk(&mut self) -> Talk {
        self.say(&format!("220 {OS_TITLE}, FTP is ready"))?;
        loop {
            let Some(line) = self.line()? else {
                self.say("500 The line is too long")?;
                continue;
            };
            let end = line.iter().position(|&byte| byte == b' ').unwrap_or(line.len());
            let verb = String::from_utf8_lossy(&line[..end]).to_ascii_uppercase();
            self.command(&verb, line.get(end + 1..).unwrap_or(&[]))?;
        }
    }

    // ---- Строки ----

    /// Одна строка клиента без перевода строки. `None` — она длиннее, чем бывает.
    fn line(&mut self) -> Talk<Option<Vec<u8>>> {
        let mut long = false;
        loop {
            if let Some(end) = self.input.iter().position(|&byte| byte == b'\n') {
                let mut line: Vec<u8> = self.input.drain(..=end).collect();
                line.truncate(end - usize::from(end > 0 && line[end - 1] == b'\r'));
                return Ok((!long).then(|| without_telnet(line)));
            }
            if self.input.len() > LINE {
                long = true;
                self.input.clear();
            }
            match self.more(if self.inside { IDLE } else { LOGIN }) {
                Err(Error::TIMEOUT) => {
                    self.say("421 Nothing heard for too long, goodbye")?;
                    return Err(Over);
                }
                other => other?,
            }
        }
    }
    /// Дополучить то, что прислал клиент.
    fn more(&mut self, time: Duration) -> Result {
        let mut part = [0; 512];
        match self.guest.socket.receive(&mut part, time)? {
            0 => Err(Error::STOPPED),
            got => {
                self.input.extend_from_slice(&part[..got]);
                Ok(())
            }
        }
    }
    fn say(&self, text: &str) -> Talk {
        self.say_bytes(text.as_bytes())
    }
    fn say_bytes(&self, text: &[u8]) -> Talk {
        Ok(self.guest.socket.send(&[text, b"\r\n"].concat(), SPEAK)?)
    }
    /// Ответ, внутри которого имя файла.
    fn say_name(&self, before: &str, name: &str, after: &str) -> Talk {
        self.say_bytes(&[before.as_bytes(), &self.names.write(name), after.as_bytes()].concat())
    }
    fn result(&self, done: Result, good: &str) -> Talk {
        match done {
            Ok(()) => self.say(good),
            Err(why) => self.refuse(why),
        }
    }
    fn refuse(&self, why: Error) -> Talk {
        self.say(&format!("{} {}", if why == Error::NO_SPACE { 452 } else { 550 }, words(why)))
    }

    // ---- Команды ----

    fn command(&mut self, verb: &str, rest: &[u8]) -> Talk {
        let old = self.old.take(); // RNTO годится только сразу после RNFR, а REST — сразу перед передачей
        let from = core::mem::take(&mut self.from);
        match verb {
            "USER" => {
                self.inside = false;
                self.user = self.names.read(rest);
                return self.say("331 And the password?");
            }
            "PASS" => return self.password(rest),
            "QUIT" => {
                self.say("221 Goodbye")?;
                return Err(Over);
            }
            "FEAT" => {
                self.names.utf8 = true; // кто читает этот список, тот увидит в нём UTF8 и дальше говорит так (RFC 2640)
                return self.say("211-Features:\r\n EPRT\r\n EPSV\r\n MDTM\r\n MFMT\r\n MLST type*;size*;modify*;perm*;\r\n REST STREAM\r\n SIZE\r\n TVFS\r\n UTF8\r\n211 End");
            }
            "SYST" => return self.say("215 UNIX Type: L8"),
            "NOOP" | "CLNT" => return self.say("200 OK"),
            "OPTS" => return self.options(rest),
            "AUTH" | "PBSZ" | "PROT" => return self.say("502 No encryption here"),
            _ if !self.inside => return self.say("530 Name and password first"),
            _ => {}
        }
        let path = |session: &mut Self| {
            let name = session.names.read(rest);
            resolve(&session.folder, &name)
        };
        match verb {
            "TYPE" => match rest.first().map(u8::to_ascii_uppercase) {
                Some(b'A' | b'I' | b'L') => self.say("200 OK, bytes go as they are"),
                _ => self.say("504 Only A and I"),
            },
            "MODE" if rest.eq_ignore_ascii_case(b"S") => self.say("200 OK"),
            "STRU" if rest.eq_ignore_ascii_case(b"F") => self.say("200 OK"),
            "MODE" | "STRU" => self.say("504 Not supported"),
            "ALLO" => self.say("202 Not needed"),
            "HELP" => self.say("214 See RFC 959 and RFC 3659"),
            "PWD" | "XPWD" => self.say_name("257 \"", &self.folder.replace('"', "\"\""), "\""),
            "CWD" | "XCWD" => {
                let target = path(self);
                self.go(target)
            }
            "CDUP" | "XCUP" => self.go(resolve(&self.folder, "..")),
            "PASV" => self.passive(false),
            "EPSV" if rest.eq_ignore_ascii_case(b"ALL") => self.say("200 OK"),
            "EPSV" if matches!(rest, b"" | b"1") => self.passive(true),
            "EPSV" => self.say("522 Only (1)"),
            "PORT" => self.active(transfer::from_port(rest)),
            "EPRT" => self.active(transfer::from_eprt(rest)),
            "REST" => match core::str::from_utf8(rest).ok().and_then(|text| text.trim().parse().ok()) {
                Some(place) => {
                    self.from = place;
                    self.say(&format!("350 The transfer will start at {place}"))
                }
                None => self.say("501 A number is needed"),
            },
            "ABOR" => {
                self.data = transfer::Way::None;
                self.say("226 Nothing to abort")
            }
            "LIST" | "NLST" => {
                let name = without_keys(rest);
                let name = self.names.read(name);
                self.list(&name, if verb == "LIST" { transfer::Form::Long } else { transfer::Form::Names })
            }
            "MLSD" => {
                let name = self.names.read(rest);
                self.list(&name, transfer::Form::Facts)
            }
            "MLST" => {
                let target = path(self);
                match self.info(&target) {
                    Ok(info) => {
                        self.say("250-About it")?;
                        self.say_name(&format!(" {}", transfer::facts(&info, share::is_system(volume_of(&target)))), &target, "")?;
                        self.say("250 End")
                    }
                    Err(why) => self.refuse(why),
                }
            }
            "SIZE" => {
                let target = path(self);
                match self.info(&target) {
                    Ok(info) if !info.folder => self.say(&format!("213 {}", info.size)),
                    Ok(_) => self.say("550 This is a folder"),
                    Err(why) => self.refuse(why),
                }
            }
            "MDTM" => match time_and_name(rest) {
                Some((time, name)) => self.set_time(time, name), // так время ставят старые клиенты
                None => {
                    let target = path(self);
                    match self.info(&target) {
                        Ok(info) => self.say(&format!("213 {}", transfer::stamp(info.modified))),
                        Err(why) => self.refuse(why),
                    }
                }
            },
            "MFMT" => match time_and_name(rest) {
                Some((time, name)) => self.set_time(time, name),
                None => self.say("501 MFMT YYYYMMDDhhmmss name"),
            },
            "RETR" => {
                let target = path(self);
                self.retrieve(&target, from)
            }
            "STOR" => {
                let target = path(self);
                self.store(&target, Some(from))
            }
            "APPE" => {
                let target = path(self);
                self.store(&target, None)
            }
            "DELE" => {
                let target = path(self);
                let done = self.may_write(&target).and_then(|()| match self.guest.files.info_itself(&target)? {
                    Info { folder: true, .. } => Err(Error::BAD_VALUE),
                    _ => self.guest.files.remove(&target),
                });
                self.result(done, "250 Deleted")
            }
            "MKD" | "XMKD" => {
                let target = path(self);
                match self.may_write(&target).and_then(|()| self.guest.files.create_folder(&target)) {
                    Ok(()) => self.say_name("257 \"", &target.replace('"', "\"\""), "\" created"),
                    Err(why) => self.refuse(why),
                }
            }
            "RMD" | "XRMD" => {
                let target = path(self);
                let done = self.may_write(&target).and_then(|()| match self.guest.files.info_itself(&target)? {
                    Info { folder: false, .. } => Err(Error::BAD_VALUE),
                    _ => self.remove_folder(target),
                });
                self.result(done, "250 Deleted")
            }
            "RNFR" => {
                let target = path(self);
                match self.may_write(&target).and_then(|()| self.guest.files.info_itself(&target)) {
                    Ok(_) => {
                        self.old = Some(target);
                        self.say("350 And the new name?")
                    }
                    Err(why) => self.refuse(why),
                }
            }
            "RNTO" => {
                let target = path(self);
                let Some(old) = old else { return self.say("503 RNFR first") };
                // Ярлык поверх своего же файла не кладём: файла бы не стало.
                let done = self.may_write(&target).and_then(|()| {
                    let files = self.guest.files;
                    if files.leads_to(&old, &target) { Err(Error::EXISTS) } else { files.rename(&old, &target) }
                });
                self.result(done, "250 Renamed")
            }
            "STAT" => {
                self.say(&format!("211-{OS_TITLE}\r\n Logged in as {}", self.user))?;
                self.say_name(" Folder ", &self.folder, "")?;
                self.say("211 End")
            }
            _ => self.say("502 No such command here"),
        }
    }

    fn password(&mut self, given: &[u8]) -> Talk {
        let given = self.names.read(given);
        let account = &self.guest.account;
        // Сравниваем оба, даже если имя неверно: по времени ответа не узнать, что именно не подошло.
        let (name, password) = (share::same(self.user.as_bytes(), account.user.as_bytes()), share::same(given.as_bytes(), account.password.as_bytes()));
        if name && password {
            self.inside = true;
            self.guest.enter();
            return self.say("230 Welcome");
        }
        os::sleep(self.guest.guard.failed(self.guest.from));
        self.mistakes += 1;
        self.say("530 Wrong name or password")?;
        if self.mistakes < 3 { Ok(()) } else { Err(Over) }
    }

    fn options(&mut self, rest: &[u8]) -> Talk {
        let text = String::from_utf8_lossy(rest).to_ascii_uppercase();
        let mut words = text.split_ascii_whitespace();
        match (words.next(), words.next()) {
            (Some("UTF8" | "UTF-8"), state) => {
                self.names.utf8 = state != Some("OFF");
                self.say(if self.names.utf8 { "200 Names are in UTF-8" } else { "200 Names are in Windows-1251" })
            }
            (Some("MLST"), _) => self.say("200 MLST OPTS type;size;modify;perm;"),
            _ => self.say("501 No such option"),
        }
    }

    fn go(&mut self, target: String) -> Talk {
        match self.info(&target) {
            Ok(info) if info.folder => {
                self.folder = target;
                self.say("250 OK")
            }
            Ok(_) => self.say("550 This is not a folder"),
            Err(why) => self.refuse(why),
        }
    }

    fn set_time(&mut self, time: u32, name: &[u8]) -> Talk {
        let name = self.names.read(name);
        let target = resolve(&self.folder, &name);
        match self.may_write(&target).and_then(|()| self.guest.files.set(&target, Some(time), None)) {
            Ok(()) => self.say_name(&format!("213 Modify={}; ", transfer::stamp(time)), &name, ""),
            Err(why) => self.refuse(why),
        }
    }

    // ---- Файлы ----

    /// Можно ли отдать это гостю. Дисков библиотеки — `/media`, `/pictures`, `/documents`, `/programs` — для сети нет вовсе: ни в
    /// списке, ни по имени (решение пользователя 29.12.2026). Это не диски, а результат поиска: ссылки на файлы, которые лежат на
    /// других дисках, и те по сети видны целиком. Через библиотеку вышла бы путаница: в «Картинки» положили бы не картинку — и куда
    /// она делась?
    fn given(&self, path: &str) -> Result {
        if self.guest.files.on_shelf(path) { Err(Error::NOT_FOUND) } else { Ok(()) }
    }
    fn info(&self, path: &str) -> Result<Info> {
        self.given(path)?;
        self.guest.files.info(path)
    }
    fn may_write(&self, path: &str) -> Result {
        self.given(path)?;
        let volume = volume_of(path);
        let inside = path.len() > volume.len() + 1;
        if inside && !share::is_system(volume) { Ok(()) } else { Err(Error::READ_ONLY) }
    }

    /// Удалить папку со всем, что в ней. Многие клиенты сами содержимое не удаляют. Ссылка внутри — не папка: удаляется она сама, а не то,
    /// на что указывает.
    fn remove_folder(&self, top: String) -> Result {
        let files = self.guest.files;
        let mut folders = Vec::from([(top, false)]);
        while let Some((folder, emptied)) = folders.pop() {
            if emptied {
                files.remove(&folder)?;
                continue;
            }
            let inside = files.list(&folder)?;
            folders.push((folder.clone(), true)); // сначала то, что внутри, потом она сама
            for (name, info) in inside {
                let path = format!("{folder}/{name}");
                if info.folder { folders.push((path, false)) } else { files.remove(&path)? }
            }
        }
        Ok(())
    }

    /// Местное время минус Гринвич и который сейчас час: в списке у свежих файлов пишут часы, у старых — год.
    fn now(&self) -> (i32, Option<u32>) {
        self.clock.as_ref().and_then(Clock::now).map_or((0, None), |now| (now.zone, Some(now.seconds)))
    }
}

// ---- Мелочи ----

/// Полный путь по текущей папке и тому, что назвал клиент.
fn resolve(folder: &str, name: &str) -> String {
    let start = if name.starts_with('/') { "" } else { folder };
    let mut parts: Vec<&str> = Vec::new();
    for part in start.split('/').chain(name.split('/')) {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            _ => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}
fn volume_of(path: &str) -> &str {
    path[1..].split('/').next().unwrap_or("")
}

/// Клиент, который хочет прервать передачу, вставляет в поток знаки telnet: байт 255 и команду. Сам байт 255 — «я» в
/// кодировке 1251 — приходит удвоенным.
fn without_telnet(line: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    let mut rest = line.into_iter().peekable();
    while let Some(byte) = rest.next() {
        match (byte, rest.peek()) {
            (255, Some(255)) => out.push(rest.next().unwrap_or(255)),
            (255, Some(240..=254)) => drop(rest.next()),
            _ => out.push(byte),
        }
    }
    out
}

/// LIST понимает имя файла, а многие клиенты пишут ключи программы ls: «LIST -la ИМЯ».
fn without_keys(rest: &[u8]) -> &[u8] {
    let mut rest = rest.trim_ascii_start();
    while rest.first() == Some(&b'-') {
        let end = rest.iter().position(|&byte| byte == b' ').unwrap_or(rest.len());
        rest = rest[end..].trim_ascii_start();
    }
    rest
}

/// «20261223121500 имя» → время и имя.
fn time_and_name(rest: &[u8]) -> Option<(u32, &[u8])> {
    let (digits, rest) = rest.split_first_chunk::<14>()?;
    let skip = rest.iter().position(|&byte| byte == b' ')?; // за секундами бывают доли: «.123»
    if (skip > 0 && rest[0] != b'.') || !digits.iter().all(u8::is_ascii_digit) || rest.len() == skip + 1 {
        return None;
    }
    let number = |from: usize, to: usize| digits[from..to].iter().fold(0, |all, digit| all * 10 + u32::from(digit - b'0'));
    let date = Date { year: number(0, 4), month: number(4, 6), day: number(6, 8), hour: number(8, 10), minute: number(10, 12), second: number(12, 14) };
    Some((date.seconds()?, &rest[skip + 1..]))
}

fn words(why: Error) -> &'static str {
    match why {
        Error::NOT_FOUND => "Not found",
        Error::EXISTS => "Already exists, or the folder is not empty",
        Error::BUSY => "Another program is using it",
        Error::NO_SPACE => "The disk is full",
        Error::NO_MEDIA => "No media in the drive",
        Error::READ_ONLY | Error::DENIED => "Only reading is possible here",
        Error::BAD_VALUE => "This name does not fit here",
        Error::TOO_BIG => "Too big",
        Error::NO_OPERATION => "This disk cannot do that",
        _ => "The disk failed",
    }
}
