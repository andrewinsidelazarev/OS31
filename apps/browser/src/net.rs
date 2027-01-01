//! Сеть: запросы страниц по HTTP и HTTPS.
//!
//! ПОЧЕМУ НЕ `os::http`. Тот умеет «дай файл» и после каждого ответа закрывает соединение. Странице нужно другое: послать сайту слова из поля
//! поиска, печенье, свои заголовки — и всё это десятками запросов подряд. Каждое новое соединение по HTTPS — это несколько поездок до
//! сервера и обратно и долгий счёт на обоих концах, поэтому соединения здесь живут, пока нужны: ответил — спрашиваем следующее.
//!
//! КАК УСТРОЕНО. Запросы лежат в очереди, их разбирают несколько рук (`HANDS`): каждая — поток со своим соединением. Рука сначала ищет
//! запрос к тому серверу, с которым уже соединена. Дел нет — подождёт, закроет соединение и уйдёт, вернув память.
//!
//! ФАЙЛ, КОТОРЫЙ НЕЛЬЗЯ ПОКАЗАТЬ (архив, образ дискеты), в память не собираем: рука видит это по заголовкам и пишет его сразу на диск.
use crate::{
    cache::{self, Found},
    inflate,
    saving::Saving,
};
use core::time::Duration;
use os::{
    Bell, Error, Mutex, Result,
    alloc::{collections::VecDeque, format, string::String, sync::Arc, vec::Vec},
    net::{Net, Socket},
    thread::{self, Thread},
};
use web::net::{Answer, Kind};

/// Столько соединений сразу. Браузеры на больших машинах держат шесть, но у каждого шифрованного соединения своя память.
const HANDS: usize = 4;
/// Столько рука держит соединение без дела: страница часто просит следующее, разобрав предыдущее.
const STAYS: u64 = 12_000_000;
const CONNECT: Duration = Duration::from_secs(15);
const ANSWER: Duration = Duration::from_secs(40);
/// Ответ больше этого в память не берём: странице столько не нужно, а памяти у платы немного.
const MOST: usize = 6 << 20;
const HEAD_MOST: usize = 64 << 10;
/// Читаем из сети такими кусками.
const PIECE: usize = 16 << 10;

/// С кем соединяться.
#[derive(Clone, PartialEq, Eq)]
pub struct Home {
    pub secure: bool,
    pub host: String,
    pub port: u16,
}
pub struct Job {
    pub id: u32,
    pub home: Home,
    /// Путь на сервере со всем, что после «?».
    pub path: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub kind: Kind,
    /// Ответ — новая страница: если это файл, его надо сохранить. `save` — сохранить, что бы ни пришло.
    pub page: bool,
    pub save: bool,
    /// Полный адрес: по нему назовём сохранённый файл.
    pub address: String,
}
pub enum Done {
    Answer(u32, Answer),
    /// Превью для статического показа. В HTTP-кэш вместо оригинала не кладём.
    Preview(u32, Answer),
    /// Ответ оказался файлом: им занимается `saving`, страница остаётся прежней.
    Kept(u32),
}
#[derive(Default)]
struct Hand {
    alive: bool,
    /// Чем занята.
    job: Option<u32>,
    cancelled: bool,
    picture: bool,
    /// Открытое соединение: закрыв его, другой поток прерывает ожидание.
    line: Option<(Home, Arc<Socket>)>,
}
struct State {
    jobs: VecDeque<Job>,
    hands: [Hand; HANDS],
    done: Vec<Done>,
    /// Браузер закрывается.
    closing: bool,
}
static STATE: Mutex<State> = Mutex::new(State { jobs: VecDeque::new(), hands: [const { Hand { alive: false, job: None, cancelled: false, picture: false, line: None } }; HANDS], done: Vec::new(), closing: false });
static BELL: Bell = Bell::new();
static THREADS: Mutex<[Option<Thread<()>>; HANDS]> = Mutex::new([const { None }; HANDS]);

/// Послать запрос. Ответ потом отдаст `take`; о том, что он пришёл, скажет `crate::engine::BELL`.
pub fn give(job: Job) {
    let hire = {
        let mut state = STATE.lock();
        let wait = job.kind == Kind::Picture && crate::engine::room() < js::TIGHT
            && (state.hands.iter().any(|hand| hand.picture) || state.jobs.iter().any(|one| one.kind == Kind::Picture));
        state.jobs.push_back(job);
        let free = state.hands.iter().filter(|hand| hand.alive && hand.job.is_none()).count();
        let place = state.hands.iter().position(|hand| !hand.alive).filter(|_| !wait && free < state.jobs.len());
        if let Some(place) = place {
            state.hands[place].alive = true;
        }
        place
    };
    if let Some(place) = hire {
        let mut threads = THREADS.lock();
        threads[place] = None; // прежний поток кончился: его память уходит здесь
        match thread::spawn(24 << 10, 4, move || work(place)) {
            Ok(thread) => threads[place] = Some(thread),
            Err(why) => {
                let mut state = STATE.lock();
                state.hands[place].alive = false;
                if !state.hands.iter().any(|hand| hand.alive) {
                    // Никто не придёт за первым запросом. Возвращаем ответ сразу,
                    // иначе до следующей навигации вкладка навсегда останется занятой.
                    os::warn!("HTTP worker did not start: {}", why);
                    while let Some(job) = state.jobs.pop_front() {
                        let answer = Answer { reason: "fail.worker".into(), no_memory: why == Error::NO_MEMORY, ..Answer::default() };
                        state.done.push(Done::Answer(job.id, answer));
                    }
                    crate::engine::BELL.ring();
                }
            }
        }
    }
    BELL.ring();
}
/// Готовые ответы.
pub fn take() -> Vec<Done> {
    core::mem::take(&mut STATE.lock().done)
}
/// Этот ответ больше не нужен.
pub fn drop_job(id: u32) {
    let mut state = STATE.lock();
    state.jobs.retain(|job| job.id != id);
    for hand in &mut state.hands {
        if hand.job == Some(id) {
            // Отмена действует и в промежутке между двумя соединениями.
            hand.cancelled = true;
            if let Some((_, socket)) = &hand.line { socket.close() }
        }
    }
}
/// Закрыть всё и дождаться, пока руки уйдут.
pub fn stop() {
    {
        let mut state = STATE.lock();
        state.closing = true;
        state.jobs.clear();
        for hand in &state.hands {
            if let Some((_, socket)) = &hand.line {
                socket.close();
            }
        }
    }
    BELL.ring();
    THREADS.lock().iter_mut().for_each(|thread| *thread = None);
}

/// Соединение и то, что из него прочитано, но ещё не разобрано.
struct Line {
    socket: Arc<Socket>,
    home: Home,
    ready: Vec<u8>,
    at: usize,
}
impl Line {
    fn open(place: usize, id: u32, home: &Home) -> Result<Line> {
        let net = if home.secure { Net::secure() } else { Net::open() }?;
        let socket = Arc::new(net.tcp()?);
        {
            let mut state = STATE.lock();
            if state.closing || state.hands[place].cancelled || state.hands[place].job != Some(id) { return Err(Error::IO) }
            state.hands[place].line = Some((home.clone(), socket.clone()));
        }
        socket.connect_to(&home.host, home.port, CONNECT)?;
        let _ = socket.no_delay();
        Ok(Line { socket, home: home.clone(), ready: Vec::new(), at: 0 })
    }
    /// Долить прочитанное. `false` — собеседник закрыл соединение.
    fn more(&mut self) -> Result<bool> {
        self.ready.drain(..self.at);
        self.at = 0;
        let from = self.ready.len();
        self.ready.resize(from + PIECE, 0);
        let got = self.socket.receive(&mut self.ready[from..], ANSWER);
        self.ready.truncate(from + *got.as_ref().unwrap_or(&0));
        Ok(got? > 0)
    }
    /// Строка до перевода строки, без него.
    fn line(&mut self) -> Result<String> {
        let mut seen = 0;
        loop {
            let rest = &self.ready[self.at..];
            if let Some(end) = rest[seen..].iter().position(|byte| *byte == b'\n').map(|end| end + seen) {
                let text = String::from_utf8_lossy(rest[..end].trim_ascii_end()).into_owned();
                self.at += end + 1;
                return Ok(text);
            }
            seen = rest.len();
            if seen > HEAD_MOST || !self.more()? {
                return Err(Error::IO);
            }
        }
    }
    /// Передать `size` байтов ответа; `None` — всё до конца соединения.
    fn pass(&mut self, size: Option<usize>, to: &mut Sink) -> Result {
        let mut left = size.unwrap_or(usize::MAX);
        while left > 0 {
            if self.at == self.ready.len() && !self.more()? {
                return if size.is_none() { Ok(()) } else { Err(Error::IO) };
            }
            let part = (self.ready.len() - self.at).min(left);
            to.take(&self.ready[self.at..self.at + part])?;
            self.at += part;
            left -= part;
        }
        Ok(())
    }
}
/// Куда складывать ответ: в память или в файл.
enum Sink {
    Memory(Vec<u8>),
    File(Saving),
}
impl Sink {
    fn take(&mut self, part: &[u8]) -> Result {
        match self {
            Sink::Memory(body) => {
                if body.len() + part.len() > MOST {
                    return Err(Error::TOO_BIG);
                }
                if body.capacity() - body.len() < part.len() {
                    crate::engine::spare_answer(body.len().max(part.len()))?;
                }
                body.try_reserve(part.len()).map_err(|_| Error::NO_MEMORY)?;
                if os::spare(part.len()).is_err() {
                    crate::engine::spare_answer(part.len())?; // место кончается: пусть страница уберёт лишнее, а ответ подождёт
                }
                body.extend_from_slice(part);
                Ok(())
            }
            Sink::File(file) => file.write(part),
        }
    }
}

/// Работа одной руки.
fn work(place: usize) {
    let mut line: Option<Line> = None;
    let mut idle = os::clock_us();
    loop {
        let heard = BELL.count();
        let job = {
            let mut state = STATE.lock();
            if state.closing {
                break;
            }
            let tight = crate::engine::room() < js::TIGHT;
            let job = choose(&mut state, line.as_ref().map(|line| &line.home), tight);
            state.hands[place].job = job.as_ref().map(|job| job.id);
            state.hands[place].picture = job.as_ref().is_some_and(|job| job.kind == Kind::Picture);
            // У свободного соединения HTTPS тоже есть буферы. Если уже тесно, не держим их двенадцать секунд.
            if job.is_none() && (tight || os::clock_us() - idle > STAYS) {
                state.hands[place].alive = false;
                state.hands[place].line = None;
                return;
            }
            job
        };
        let Some(mut job) = job else {
            BELL.wait(heard, Duration::from_secs(2));
            continue;
        };
        let done = perform(place, &mut job, &mut line);
        {
            let mut state = STATE.lock();
            let hand = &mut state.hands[place];
            hand.job = None;
            let active = !core::mem::take(&mut hand.cancelled);
            if !active { line = None }
            hand.picture = false;
            if line.is_none() {
                state.hands[place].line = None;
            }
            // Kept уже послан после заголовков. Конец записи виден через saving.
            if active && !matches!(done, Done::Kept(_)) { state.done.push(done) }
        }
        crate::engine::BELL.ring();
        idle = os::clock_us();
    }
    STATE.lock().hands[place] = Hand::default();
}
/// Какой запрос взять руке, соединённой с `home`. Свой — первым; чужой — только если с ним не соединена другая свободная рука: она возьмёт
/// его сама и сразу, без нового соединения.
fn choose(state: &mut State, home: Option<&Home>, tight: bool) -> Option<Job> {
    // При нехватке памяти первыми идут данные страницы, скрипты и стили. Картинки берём по одной:
    // четырём соединениям с буферами и четырём ответам вместе места может не хватить даже для маленьких обложек.
    if tight {
        if let Some(at) = state.jobs.iter().position(|job| job.kind != Kind::Picture) {
            return state.jobs.remove(at);
        }
        return if state.hands.iter().any(|hand| hand.picture) { None } else { state.jobs.pop_front() };
    }
    let own = state.jobs.iter().position(|job| home == Some(&job.home));
    let any = || state.jobs.iter().position(|job| !state.hands.iter().any(|hand| hand.job.is_none() && hand.line.as_ref().is_some_and(|line| line.0 == job.home)));
    let at = own.or_else(any)?;
    state.jobs.remove(at)
}
/// Выполнить запрос: из кэша, а нет там — из сети.
fn perform(place: usize, job: &mut Job, line: &mut Option<Line>) -> Done {
    // Программа сама спрашивает сайт о своей копии или просит кусок файла — это её дело, в кэш не вмешиваемся.
    const OWN: [&str; 5] = ["range", "authorization", "if-none-match", "if-modified-since", "if-range"];
    let header = |name: &str| job.headers.iter().find(|(own, _)| own.eq_ignore_ascii_case(name)).map(|(_, value)| value.to_ascii_lowercase());
    let rule = header("cache-control").unwrap_or_default();
    if job.method != "GET" || job.save || rule.contains("no-store") || OWN.iter().any(|name| header(name).is_some()) {
        return fetch(place, job, line);
    }
    let address = String::from(job.address.split('#').next().unwrap_or(""));
    let count = job.headers.len();
    match cache::find(&address, job.kind, rule.contains("no-cache") || rule.contains("max-age=0")) {
        Some(Found::Fresh(answer)) => return Done::Answer(job.id, answer),
        Some(Found::Old { tag, changed }) => {
            let ask = [("If-None-Match", tag), ("If-Modified-Since", changed)].into_iter().filter(|(_, value)| !value.is_empty());
            job.headers.extend(ask.map(|(name, value)| (name.into(), value)));
        }
        None => {}
    }
    let mut done = fetch(place, job, line);
    if let Done::Answer(_, answer) = &mut done {
        if answer.status == 304 && job.headers.len() > count {
            match cache::same(&address, job.kind, answer) {
                Some(kept) => *answer = kept,
                None => {
                    // Копия за это время пропала: просим файл целиком.
                    job.headers.truncate(count);
                    return fetch(place, job, line);
                }
            }
        } else {
            cache::keep(&address, job.kind, answer);
        }
    }
    done
}
fn fetch(place: usize, job: &Job, line: &mut Option<Line>) -> Done {
    if line.as_ref().is_some_and(|line| line.home != job.home) {
        *line = None;
    }
    // Если сервер принял POST, а связь пропала до первой строки ответа,
    // повтор мог бы выполнить действие второй раз.
    let mut retry = line.is_some() && matches!(job.method.as_str(), "GET" | "HEAD" | "OPTIONS");
    loop {
        let active = || {
            let state = STATE.lock();
            !state.closing && !state.hands[place].cancelled && state.hands[place].job == Some(job.id)
        };
        if !active() { return Done::Answer(job.id, Answer::default()) }
        let result = match line.take() {
            Some(line) => Ok(line),
            None => Line::open(place, job.id, &job.home),
        };
        let mut now = match result {
            Ok(now) => now,
            Err(_) if !active() => return Done::Answer(job.id, Answer::default()),
            Err(why) => return Done::Answer(job.id, failed(why, job, true)),
        };
        let mut begun = false;
        match talk(&mut now, job, &mut begun) {
            Ok((done, keep)) => {
                if keep {
                    *line = Some(now);
                }
                return done;
            }
            // Старое соединение сервер мог закрыть, пока оно лежало без дела: это не отказ, пробуем с новым.
            Err(_) if !active() => return Done::Answer(job.id, Answer::default()),
            Err(_) if retry && !begun => retry = false,
            Err(why) => return Done::Answer(job.id, failed(why, job, false)),
        }
    }
}
/// Ответа нет. Почему — ключ слов программы.
fn failed(why: Error, job: &Job, connecting: bool) -> Answer {
    let online = || Net::open().ok().and_then(|net| net.link(0)).is_some_and(|link| link.flags & os::abi::NET_ONLINE != 0);
    let found = || Net::open().is_ok_and(|net| net.find(&job.home.host, CONNECT).is_ok());
    if matches!(why, Error::NO_MEMORY | Error::TOO_BIG) {
        os::warn!("an answer from the network is lost: HTTP {}: {:?}, {} KB free", if why == Error::TOO_BIG { "size limit" } else { "out of memory" },
            job.kind, crate::engine::room() >> 10);
    }
    let reason = if why.barred().is_some() {
        "fail.closed"
    } else if why == Error::TOO_BIG {
        "fail.limit"
    } else if why == Error::NO_MEMORY {
        "fail.memory"
    } else if !online() {
        "fail.offline"
    } else if connecting && !found() {
        "fail.name"
    } else if job.home.secure && connecting {
        "fail.secure"
    } else {
        "fail.silent"
    };
    Answer { status: 0, reason: reason.into(), no_memory: why == Error::NO_MEMORY, ..Answer::default() }
}
/// Спросить и выслушать. Второе в ответе — годится ли соединение для следующего запроса.
fn talk(line: &mut Line, job: &Job, begun: &mut bool) -> Result<(Done, bool)> {
    let usual = if job.home.secure { 443 } else { 80 };
    let port = if job.home.port == usual { String::new() } else { format!(":{}", job.home.port) };
    let mut text = format!("{} {} HTTP/1.1\r\nHost: {}{port}\r\nConnection: keep-alive\r\nAccept-Encoding: gzip, deflate\r\n", job.method, job.path, job.home.host);
    for (name, value) in &job.headers {
        // Перевод строки внутри слова начал бы новую строку запроса, а то и второй запрос.
        if !name.contains(['\r', '\n', '\0', ':']) && !value.contains(['\r', '\n', '\0']) {
            text += &format!("{name}: {value}\r\n");
        }
    }
    if !job.body.is_empty() || !matches!(job.method.as_str(), "GET" | "HEAD" | "OPTIONS") {
        text += &format!("Content-Length: {}\r\n", job.body.len());
    }
    text += "\r\n";
    let mut data = text.into_bytes();
    data.extend_from_slice(&job.body);
    line.socket.send(&data, ANSWER)?;
    drop(data);
    loop {
        let first = line.line()?;
        *begun = true;
        let mut words = first.splitn(3, ' ');
        let old = words.next().is_some_and(|word| word == "HTTP/1.0");
        let status: u16 = words.next().and_then(|word| word.trim().parse().ok()).ok_or(Error::IO)?;
        let reason = words.next().unwrap_or("").trim().into();
        let mut headers: Vec<(String, String)> = Vec::new();
        loop {
            let text = line.line()?;
            if text.is_empty() {
                break;
            }
            if headers.len() > 200 {
                return Err(Error::IO);
            }
            if let Some((name, value)) = text.split_once(':') {
                headers.push((name.trim().into(), value.trim().into()));
            }
        }
        if (100..200).contains(&status) {
            continue; // «подожди, сейчас отвечу»
        }
        let mut answer = Answer { status, reason, headers, ..Answer::default() };
        let has = |name: &str, word: &str| answer.header(name).is_some_and(|value| value.to_ascii_lowercase().contains(word));
        let chunked = has("transfer-encoding", "chunked");
        let packed = has("content-encoding", "gzip") || has("content-encoding", "deflate");
        let mut keep = !has("connection", "close") && !(old && !has("connection", "keep-alive"));
        let size: Option<usize> = answer.header("content-length").and_then(|size| size.trim().parse().ok());
        let empty = job.method == "HEAD" || matches!(status, 204 | 304);
        let file = job.page && (200..300).contains(&status) && (job.save || web::tab::is_file(&answer));
        let mut sink = Sink::Memory(Vec::new());
        if file && !packed {
            let url = web::url::Url::parse(&job.address, None).ok_or(Error::BAD_VALUE)?;
            sink = Sink::File(Saving::begin(&web::tab::file_name(&url, &answer), &job.home.host, size.filter(|_| !chunked).map(|size| size as u64))?);
            // Странице больше ждать нечего: дальше файлом занимается эта рука.
            STATE.lock().done.push(Done::Kept(job.id));
            crate::engine::BELL.ring();
        } else if let Some(size) = size.filter(|_| !chunked && !empty) {
            if size > MOST {
                return Err(Error::TOO_BIG);
            }
            // Для показа TSafari декодирует ровно один кадр. Пока открыто TLS-соединение,
            // целая анимация часто не помещается. Скачивания, fetch и обычные файлы не трогаем.
            let preview = job.kind == Kind::Picture && status == 200 && !packed && !job.save
                && size > 256 << 10 && crate::engine::room() < js::TIGHT + size
                && answer.header("content-type").is_some_and(|s| s.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("image/gif"));
            if preview {
                // Проверяем только ограниченное начало. Если сам кадр большой, читаем обычным способом.
                let mut have = 0;
                while have < (256 << 10) {
                    let step = PIECE.min((256 << 10) - have);
                    line.pass(Some(step), &mut sink)?;
                    have += step;
                    if let Sink::Memory(body) = &mut sink && let Some(end) = web::pictures::gif_frame(body) {
                        body.truncate(end);
                        body.push(0x3b);
                        answer.body = core::mem::take(body);
                        answer.headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-length"));
                        os::info!("GIF preview: {} of {} bytes", end + 1, size);
                        // Остаток ответа на этом соединении не читаем. Следующему запросу нужна новая линия.
                        return Ok((Done::Preview(job.id, answer), false));
                    }
                }
                crate::engine::spare_answer(size)?;
                if let Sink::Memory(body) = &mut sink {
                    body.try_reserve_exact(size - have).map_err(|_| Error::NO_MEMORY)?;
                }
                line.pass(Some(size - have), &mut sink)?;
                if let Sink::Memory(body) = sink {
                    answer.body = body;
                    return Ok((Done::Answer(job.id, answer), keep));
                }
                return Err(Error::IO);
            }
            crate::engine::spare_answer(size)?;
            sink = Sink::Memory(Vec::with_capacity(size));
        }
        let taken = if empty {
            Ok(())
        } else if chunked {
            chunks(line, &mut sink)
        } else {
            keep &= size.is_some();
            line.pass(size, &mut sink)
        };
        match sink {
            Sink::File(saving) => {
                saving.end(taken);
                return Ok((Done::Kept(job.id), taken.is_ok() && keep));
            }
            Sink::Memory(body) => {
                taken?;
                answer.body = if packed && !body.is_empty() {
                    crate::engine::spare_answer((body.len() * 4).min(MOST))?;
                    inflate::unpack(&body, MOST).ok_or(Error::IO)?
                } else {
                    body
                };
                return Ok((Done::Answer(job.id, answer), keep));
            }
        }
    }
}
/// Ответ идёт кусками, и перед каждым — его размер шестнадцатеричным числом. Кусок нулевого размера — конец.
fn chunks(line: &mut Line, sink: &mut Sink) -> Result {
    loop {
        let text = line.line()?;
        let size = usize::from_str_radix(text.split(';').next().unwrap_or("").trim(), 16).map_err(|_| Error::IO)?;
        if size == 0 {
            while !line.line()?.is_empty() {}
            return Ok(());
        }
        line.pass(Some(size), sink)?;
        line.line()?;
    }
}
