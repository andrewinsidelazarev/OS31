//! Запросы страницы — через посредника `tools/webcache.py`, каждый в своём потоке.
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    net::TcpStream,
    os::windows::fs::OpenOptionsExt,
    sync::{
        Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
};
use web::{
    net::{Answer, Kind},
    tab::Outgoing,
    url::Url,
};

/// Столько дел разом, не больше: остальные ждут. Настоящая программа ведёт четыре загрузки, а картинки распаковывает по одной.
pub struct Gate(Mutex<usize>, Condvar);
impl Gate {
    pub const fn new(places: usize) -> Gate {
        Gate(Mutex::new(places), Condvar::new())
    }
    pub fn pass<T>(&self, work: impl FnOnce() -> T) -> T {
        *self.1.wait_while(self.0.lock().unwrap(), |places| *places == 0).unwrap() -= 1;
        let done = work();
        *self.0.lock().unwrap() += 1;
        self.1.notify_one();
        done
    }
}
static HANDS: Gate = Gate::new(4);
pub static DESK: Gate = Gate::new(1);

pub fn send(port: u16, one: Outgoing, to: Sender<(u32, Answer)>) {
    std::thread::spawn(move || {
        let answer = HANDS.pass(|| fetch(port, &one.url, &one.method, &one.headers, &one.body, one.kind)).unwrap_or_default();
        let _ = to.send((one.id, answer));
    });
}
/// Есть ли место для стольких байтов. Нет — просит страницу освободить своё и немного ждёт, как `engine::spare` программы.
pub fn spare(bytes: usize) -> bool {
    let enough = || crate::memory::room().is_none_or(|room| room >= bytes + js::LAST);
    for _ in 0..30 {
        if enough() {
            return true;
        }
        NEED.store(true, Ordering::Release);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    enough()
}
pub fn fetch(port: u16, url: &Url, method: &str, headers: &[(String, String)], body: &[u8], kind: Kind) -> Option<Answer> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    let path = format!("/{}/{}{}{}", url.scheme, url.get("host"), url.path, url.query.as_ref().map_or(String::new(), |query| format!("?{query}")));
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (name, value) in headers {
        head += &format!("{name}: {value}\r\n");
    }
    head += "\r\n";
    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(body).ok()?;
    let mut data = Vec::new();
    let mut part = [0; 16384];
    loop {
        let size = stream.read(&mut part).ok()?;
        if size == 0 {
            break;
        }
        // Как в настоящей программе: странице должно остаться её последнее место, а файлу можно отказать.
        let more = if data.capacity() - data.len() < size { data.len().max(size) } else { 0 };
        if more != 0 && !spare(2 * more) {
            return None;
        }
        data.extend_from_slice(&part[..size]);
    }
    let end = data.windows(4).position(|part| part == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&data[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.splitn(3, ' ').skip(1);
    let status = first.next()?.parse().ok()?;
    let reason = first.next().unwrap_or("").into();
    let headers = lines.filter_map(|line| line.split_once(':')).map(|(name, value)| (name.into(), value.trim().into())).collect();
    if matches!(status, 502 | 504) {
        return None;
    }
    let mut answer = Answer { status, reason, headers, body: { data.drain(..end + 4); data.shrink_to_fit(); data }, ..Answer::default() };
    let lasts = answer.header("etag").is_some() || answer.header("last-modified").is_some();
    if kind != Kind::Other && method == "GET" && status == 200 && lasts && !answer.header("cache-control").is_some_and(|rule| rule.contains("no-store")) {
        answer.kept = DISK.lock().ok()?.push(&answer.body);
    }
    Some(answer)
}
/// Файлу не хватило памяти: странице пора убрать лишнее.
pub static NEED: AtomicBool = AtomicBool::new(false);
/// Диск, где настоящая программа держит кэш: файл рядом с пробной программой. В памяти его держать нельзя — она посчиталась бы странице.
static DISK: Mutex<Disk> = Mutex::new(Disk { file: None, places: Vec::new(), size: 0 });
struct Disk {
    file: Option<File>,
    /// Где в файле начинается каждый ответ и сколько в нём байтов.
    places: Vec<(u64, usize)>,
    size: u64,
}
impl Disk {
    fn file(&mut self) -> &mut File {
        self.file.get_or_insert_with(|| {
            let name = std::env::temp_dir().join(format!("tsafari-probe-{}.disk", std::process::id()));
            // Windows удалит такой файл сама, когда программа кончится.
            OpenOptions::new().read(true).write(true).create(true).truncate(true).custom_flags(0x0400_0000).open(name).expect("disk")
        })
    }
    fn push(&mut self, data: &[u8]) -> u64 {
        let at = self.size;
        let file = self.file();
        file.seek(SeekFrom::Start(at)).and_then(|_| file.write_all(data)).expect("disk");
        self.places.push((at, data.len()));
        self.size += data.len() as u64;
        self.places.len() as u64
    }
    fn read(&mut self, at: u64, to: &mut [u8]) -> bool {
        let file = self.file();
        file.seek(SeekFrom::Start(at)).and_then(|_| file.read_exact(to)).is_ok()
    }
}
pub fn kept(number: u64, at: usize, to: &mut [u8]) -> bool {
    let mut disk = DISK.lock().unwrap();
    let Some(&(start, size)) = disk.places.get(number as usize - 1) else { return false };
    at + to.len() <= size && disk.read(start + at as u64, to)
}
pub fn body(number: u64) -> Vec<u8> {
    let mut disk = DISK.lock().unwrap();
    let (start, size) = disk.places[number as usize - 1];
    let mut data = vec![0; size];
    disk.read(start, &mut data);
    data
}
