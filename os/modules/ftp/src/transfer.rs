//! Передача: второе соединение FTP, списки папок, чтение и запись файлов.
use crate::{Over, Session, Talk, moving::Part, resolve, share, volume_of};
use core::time::Duration;
use os::{
    Error, Result,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    files::Info,
    net::{Address, Socket},
    time::Date,
};

/// Как откроется второе соединение.
pub enum Way {
    None,
    /// Клиент придёт к нам (PASV, EPSV).
    Wait(Socket),
    /// Мы придём к клиенту (PORT, EPRT).
    Go(Address),
}

const CONNECT: Duration = Duration::from_secs(20);
const STEP: Duration = Duration::from_secs(1); // чаще, чем раз в секунду, заглядывать в управляющее соединение незачем
const SILENCE: u32 = 60; // столько шагов без единого байта — клиент пропал
const PART: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// Как у `ls -l`: LIST.
    Long,
    /// Одни имена: NLST.
    Names,
    /// Свойства в точном виде: MLSD.
    Facts,
}

/// Чем кончилась передача.
enum End {
    Done,
    /// Ошибка нашего диска.
    Disk(Error),
    /// Соединение оборвалось или клиент замолчал.
    Lost,
    /// Клиент передумал: ABOR.
    Stopped,
    /// Ушёл совсем.
    Gone,
}
impl End {
    /// То же для виджета передачи: ошибка нашего диска — не обрыв связи.
    fn told(&self) -> u32 {
        match self {
            End::Done => NET_FLOW_DONE,
            End::Disk(Error::NO_SPACE) => NET_FLOW_FULL,
            End::Disk(_) => NET_FLOW_FAILED,
            End::Lost | End::Stopped | End::Gone => NET_FLOW_BROKEN,
        }
    }
}

/// «192,168,1,2,19,137» → адрес.
pub fn from_port(text: &[u8]) -> Option<Address> {
    let mut parts = core::str::from_utf8(text).ok()?.trim().split(',').map(str::parse::<u8>);
    let mut six = [0; 6];
    for place in &mut six {
        *place = parts.next()?.ok()?;
    }
    let [a, b, c, d, high, low] = six;
    parts.next().is_none().then(|| Address { ip: [a, b, c, d], port: u16::from_be_bytes([high, low]) })
}
/// «|1|192.168.1.2|5001|» → адрес.
pub fn from_eprt(text: &[u8]) -> Option<Address> {
    let text = core::str::from_utf8(text).ok()?.trim();
    let mut parts = text.split(text.chars().next()?).skip(1);
    if parts.next()? != "1" {
        return None;
    }
    let mut ip = [0; 4];
    let mut numbers = parts.next()?.split('.').map(str::parse::<u8>);
    for place in &mut ip {
        *place = numbers.next()?.ok()?;
    }
    numbers.next().is_none().then_some(Address { ip, port: parts.next()?.parse().ok()? })
}

/// Время в виде «20261223121500»; неизвестное — 1980 год: раньше у FAT не бывает.
pub fn stamp(seconds: u32) -> String {
    let d = Date::of(if seconds == 0 { 315_532_800 } else { seconds });
    format!("{:04}{:02}{:02}{:02}{:02}{:02}", d.year, d.month, d.day, d.hour, d.minute, d.second)
}
/// Свойства файла для MLST и MLSD, с пробелом в конце.
pub fn facts(info: &Info, read_only: bool) -> String {
    if info.link {
        return format!("type=OS.unix=symlink;modify={};perm={}; ", stamp(info.modified), if read_only { "elr" } else { "adelfrw" });
    }
    let fixed = read_only || info.marks & FILES_READ_ONLY != 0;
    let perm = match (info.folder, fixed) {
        (true, true) => "el",
        (true, false) => "cdeflmp",
        (false, true) => "r",
        (false, false) => "adfrw",
    };
    let size = if info.folder { String::new() } else { format!("size={};", info.size) };
    format!("type={};{size}modify={};perm={perm}; ", if info.folder { "dir" } else { "file" }, stamp(info.modified))
}
/// Строка, как у `ls -l`.
fn long(info: &Info, read_only: bool, zone: i32, now: Option<u32>) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let fixed = read_only || info.marks & FILES_READ_ONLY != 0;
    let modified = if info.modified == 0 { 315_532_800 } else { info.modified.saturating_add_signed(zone) };
    let date = Date::of(modified);
    let recent = now.is_some_and(|now| {
        let now = now.saturating_add_signed(zone);
        modified <= now.saturating_add(86400) && now.saturating_sub(modified) < 180 * 86400
    });
    let when = if recent { format!("{:02}:{:02}", date.hour, date.minute) } else { format!("{:>5}", date.year) };
    let mode = match (info.folder, fixed) {
        _ if info.link => "lrwxrwxrwx",
        (true, true) => "dr-xr-xr-x",
        (true, false) => "drwxr-xr-x",
        (false, true) => "-r--r--r--",
        (false, false) => "-rw-r--r--",
    };
    format!("{mode} 1 ftp ftp {:>10} {} {:>2} {when} ", info.size, MONTHS[date.month as usize - 1], date.day)
}

impl Session<'_> {
    // ---- Соединение ----

    pub(crate) fn passive(&mut self, extended: bool) -> Talk {
        let net = &self.guest.net;
        let opened = net.listen(0, 1).and_then(|socket| Ok((socket.own()?.port, self.guest.socket.own()?.ip, socket)));
        let Ok((port, [a, b, c, d], socket)) = opened else { return self.say("425 No free port") };
        self.data = Way::Wait(socket);
        self.say(&if extended { format!("229 Come to (|||{port}|)") } else { format!("227 Come to ({a},{b},{c},{d},{},{})", port >> 8, port & 255) })
    }
    /// Соединяемся только с самим клиентом: иначе нашими руками можно было бы стучаться в чужие порты.
    pub(crate) fn active(&mut self, to: Option<Address>) -> Talk {
        match to {
            Some(to) if to.ip == self.guest.from.ip && to.port >= 1024 => {
                self.data = Way::Go(to);
                self.say("200 OK")
            }
            Some(_) => self.say("504 Only your own address"),
            None => self.say("501 This is not an address"),
        }
    }
    fn connect(&mut self) -> Result<Socket> {
        match core::mem::replace(&mut self.data, Way::None) {
            Way::None => Err(Error::BAD_VALUE),
            Way::Go(to) => {
                let socket = self.guest.net.tcp()?;
                socket.connect(to, CONNECT)?;
                Ok(socket)
            }
            Way::Wait(listener) => loop {
                let (socket, from) = listener.accept(CONNECT)?;
                if from.ip == self.guest.from.ip {
                    return Ok(socket);
                }
            },
        }
    }
    /// Открыть второе соединение и сказать об этом. `None` — не вышло, клиент уже знает.
    fn begin(&mut self, what: &str) -> Talk<Option<Socket>> {
        if matches!(self.data, Way::None) {
            self.say("425 PASV or PORT first")?;
            return Ok(None);
        }
        self.say(&format!("150 {what}"))?;
        match self.connect() {
            Ok(socket) => Ok(Some(socket)),
            Err(_) => self.say("425 The second connection failed").map(|()| None),
        }
    }
    fn end(&mut self, socket: Socket, end: End) -> Talk {
        if matches!(end, End::Done) {
            let _ = socket.finish();
        }
        drop(socket); // сперва закрыть: по этому клиент и узнаёт конец файла
        match end {
            End::Done => self.say("226 Done"),
            End::Disk(why) => self.say(&format!("{} {}", if why == Error::NO_SPACE { 452 } else { 451 }, crate::words(why))),
            End::Lost => self.say("426 The second connection is lost"),
            End::Stopped => {
                self.say("426 Stopped")?;
                self.say("226 OK")
            }
            End::Gone => Err(Over),
        }
    }

    /// Не сказал ли клиент посреди передачи «хватит». Другие команды подождут своей очереди.
    fn interrupted(&mut self) -> Option<End> {
        while self.guest.net.ready(&[(&self.guest.socket, NET_CAN_RECEIVE)], Duration::ZERO).is_ok() {
            if self.input.len() > 4096 || self.more(Duration::ZERO).is_err() {
                return Some(End::Gone);
            }
        }
        let mut from = 0;
        while let Some(size) = self.input[from..].iter().position(|&byte| byte == b'\n') {
            let line = &self.input[from..from + size];
            let word = line.iter().position(|&byte| byte < 240).map_or(line, |at| &line[at..]).trim_ascii(); // впереди бывают знаки telnet
            if word.eq_ignore_ascii_case(b"ABOR") {
                self.input.drain(from..=from + size);
                return Some(End::Stopped);
            }
            from += size + 1;
        }
        None
    }
    fn send(&mut self, socket: &Socket, data: &[u8]) -> core::result::Result<(), End> {
        if let Some(end) = self.interrupted() {
            return Err(end);
        }
        socket.send(data, STEP * SILENCE).map_err(|_| self.interrupted().unwrap_or(End::Lost))
    }

    // ---- Списки ----

    pub(crate) fn list(&mut self, name: &str, form: Form) -> Talk {
        let path = resolve(&self.folder, name);
        let system = share::is_system(volume_of(&path));
        // Маска бывает только в последнем слове: LIST *.TRD
        let (folder, mask) = match path.rsplit_once('/') {
            Some((folder, last)) if last.contains(['*', '?']) => (if folder.is_empty() { "/" } else { folder }, last),
            _ => (path.as_str(), ""),
        };
        let files = self.guest.files;
        let found = match self.info(folder) {
            Ok(info) if info.folder => files.list(folder),
            Ok(info) if form != Form::Facts => Ok(vec![(folder.rsplit('/').next().unwrap_or("").into(), info)]),
            Ok(_) => return self.say("501 This is not a folder"),
            Err(why) => Err(why),
        };
        let found = match found {
            Ok(found) => found,
            Err(why) => return self.refuse(why),
        };
        let Some(socket) = self.begin("Here is the list")? else { return Ok(()) };
        let (zone, now) = self.now();
        let mut text = Vec::with_capacity(4096);
        let mut end = End::Done;
        // В корне — список дисков: без библиотеки и, пока его не попросили показать, без диска самой ОС.
        let disks: Vec<String> = if folder == "/" { files.disks().unwrap_or_default().into_iter().map(|disk| disk.name).collect() } else { Vec::new() };
        let shown = |name: &str| folder != "/" || disks.iter().any(|disk| disk == name) && (!share::is_system(name) || share::system_shown());
        for (name, info) in found.iter().filter(|(name, _)| (mask.is_empty() || share::fits(mask, name)) && shown(name)) {
            let fixed = system || (folder == "/" && share::is_system(name));
            match form {
                Form::Long => text.extend_from_slice(long(info, fixed, zone, now).as_bytes()),
                Form::Facts => text.extend_from_slice(facts(info, fixed).as_bytes()),
                Form::Names => {}
            }
            text.extend_from_slice(&self.names.write(name));
            if info.link
                && form == Form::Long
                && let Ok(target) = files.target(&format!("{}/{name}", folder.trim_end_matches('/')))
            {
                text.extend_from_slice(b" -> ");
                text.extend_from_slice(&self.names.write(&target));
            }
            text.extend_from_slice(b"\r\n");
            if text.len() > PART / 2 {
                if let Err(why) = self.send(&socket, &text) {
                    end = why;
                    break;
                }
                text.clear();
            }
        }
        if matches!(end, End::Done)
            && let Err(why) = self.send(&socket, &text)
        {
            end = why;
        }
        self.end(socket, end)
    }

    // ---- Файлы ----

    /// Прошёл ещё кусок файла: рассказать об этом виджету на экране. FTP передаёт по одному файлу, поэтому номер у них общий.
    fn moved(&mut self, comes: bool, path: &str, total: u64, before: u64, bytes: usize) {
        let name = path.rsplit('/').next().unwrap_or(path);
        self.moving.moved(&self.guest.net, self.guest.from, Part { file: 0, comes, name, total, before, bytes: bytes as u64 });
    }
    pub(crate) fn retrieve(&mut self, path: &str, from: u64) -> Talk {
        let file = match self.given(path).and_then(|()| self.guest.files.file(path, FILES_FOR_READ)) {
            Ok(file) => file,
            Err(why) => return self.refuse(why),
        };
        if from > file.size() {
            return self.say("554 The file is shorter");
        }
        let Some(socket) = self.begin(&format!("Sending {} bytes", file.size() - from))? else { return Ok(()) };
        let (mut buffer, mut at) = (vec![0; PART], from);
        let end = loop {
            let got = match file.read_at(at, &mut buffer) {
                Ok(0) => break End::Done,
                Ok(got) => got,
                Err(why) => break End::Disk(why),
            };
            at += got as u64;
            if let Err(why) = self.send(&socket, &buffer[..got]) {
                break why;
            }
            self.moved(false, path, file.size() - from, at - from - got as u64, got);
        };
        drop(file);
        self.moving.over(0, end.told());
        self.end(socket, end)
    }

    /// Записать файл. `from` — с какого места (ноль — заново), `None` — дописать в конец.
    pub(crate) fn store(&mut self, path: &str, from: Option<u64>) -> Talk {
        let how = FILES_FOR_WRITE | FILES_CREATE | if from == Some(0) { FILES_EMPTY } else { 0 };
        let file = match self.may_write(path).and_then(|()| self.guest.files.file(path, how)) {
            Ok(file) => file,
            Err(why) => return self.refuse(why),
        };
        let mut at = from.unwrap_or(file.size());
        if at > file.size() {
            return self.say("554 The file is shorter");
        }
        let Some(socket) = self.begin("Send it")? else { return Ok(()) };
        let (mut buffer, mut used) = (vec![0; PART], 0);
        let begun = at;
        let mut end = loop {
            // Пишем полными частями: сеть приносит данные мелкими кусками, а диск любит крупные.
            let mut last = None;
            let mut silence = 0;
            while used < PART && last.is_none() {
                match socket.receive(&mut buffer[used..], STEP) {
                    Ok(0) => last = Some(End::Done),
                    Ok(got) => (used, silence) = (used + got, 0),
                    Err(Error::TIMEOUT) if silence < SILENCE => silence += 1,
                    Err(_) => last = Some(End::Lost),
                }
                if silence > 0 || last.is_some() {
                    // ABOR важнее конца данных: клиент мог закрыть соединение как раз потому, что передумал.
                    last = self.interrupted().or(last);
                }
            }
            if let Err(why) = file.write_at(at, &buffer[..used]) {
                break End::Disk(why);
            }
            self.moved(true, path, 0, at - begun, used); // сколько пришлют всего, FTP не говорит
            (at, used) = (at + used as u64, 0);
            if let Some(end) = last {
                break end;
            }
            if let Some(end) = self.interrupted() {
                break end;
            }
        };
        // Дописывали в середину — прежний хвост остался бы за новыми данными.
        if matches!(end, End::Done)
            && from.is_some_and(|from| from > 0)
            && at < file.size()
            && let Err(why) = file.resize(at)
        {
            end = End::Disk(why);
        }
        if let Err(why) = file.close()
            && !matches!(end, End::Gone)
        {
            end = End::Disk(why);
        }
        self.moving.over(0, end.told());
        self.end(socket, end)
    }
}
