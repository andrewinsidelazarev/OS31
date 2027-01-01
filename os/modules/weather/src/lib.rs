//! Служба weather: погода в месте, которое выбрал человек. Договор — `abi/weather.h`.
//!
//! Устроена как служба точного времени `nettime`: главный поток отвечает на вызовы и следит за часами, а в интернет ходит
//! отдельный поток — запрос длится секунды, и всё это время служба должна отвечать «прогноз вот такой» мгновенно.
//!
//! Место — это название и координаты из настроек. Как искать координаты по названию и как спросить каждую из служб погоды,
//! написано в `sources.rs`; сам запрос — в `web.rs`; разбор ответа — в `os::json`.
#![no_std]

mod sources;
mod web;

use core::time::Duration;
use os::{
    Error, FOREVER, Message, Port, Request, Result, Watchers,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    bytes_of, info,
    json::Json,
    net::Net,
    settings::{News, Settings},
    time::Clock,
    warn,
    worker::Worker,
};
use sources::{Clocks, Point, SOURCES};
use web::Trouble;

os::program!(main);

/// Мс между запросами прогноза; паузы, когда служба погоды не ответила.
const EVERY: u64 = 3_600_000;
const RETRY: core::ops::RangeInclusive<u64> = 10_000..=900_000;
/// Мс тишины после смены настроек, прежде чем спрашивать прогноз.
const SETTLE: u64 = 300;
/// Столько программ могут ждать ответа справочника разом.
const SEEKERS: usize = 8;

/// Дело для потока, который ходит в интернет.
enum Job {
    /// Прогноз для этой точки у службы погоды с этим номером. Точки нет — сначала найти её по названию и стране.
    Forecast { source: usize, at: Option<Point>, name: String, country: String, clocks: Clocks },
    /// Места с таким названием, ответ на таком языке.
    Find { name: String, language: String },
}
enum Done {
    Forecast { source: usize, at: Option<Point>, report: core::result::Result<weather_report, Trouble> },
    Found(core::result::Result<Vec<weather_place>, Trouble>),
}
static ASKING: Worker<Job, Done> = Worker::new();

/// Спросить справочник мест.
fn find(name: &str, language: &str, country: &str, count: u32) -> core::result::Result<Vec<weather_place>, Trouble> {
    let body = web::get(sources::PLACES_HOST, &sources::places_path(name, language, country, count))?;
    Json::parse(&body).as_ref().and_then(sources::places_read).ok_or(Trouble::Strange)
}
/// Поток, который ходит в интернет: одно дело за раз.
fn work(job: Job, tell: &dyn Fn(Done)) {
    match job {
        Job::Find { name, language } => tell(Done::Found(find(&name, &language, "", WEATHER_FOUND))),
        Job::Forecast { source, at, name, country, clocks } => {
            // Координат в настройках нет — берём первое место с таким названием. Кириллицу справочник ищет по-русски.
            let language = if name.is_ascii() { "en" } else { "ru" };
            let at = match at {
                Some(at) => Ok(at),
                None => find(&name, language, &country, 1)
                    .and_then(|found| found.first().map(|place| Point { latitude: place.latitude, longitude: place.longitude }).ok_or(Trouble::Refused(404))),
            };
            let ask = |at: Point| {
                let body = web::get(SOURCES[source].host, &(SOURCES[source].path)(at))?;
                Json::parse(&body).as_ref().and_then(|answer| (SOURCES[source].read)(answer, clocks)).ok_or(Trouble::Strange)
            };
            tell(Done::Forecast { source, at: at.ok(), report: at.and_then(ask) });
        }
    }
}

struct Weather {
    settings: Settings,
    clock: Option<Clock>,
    watchers: Watchers,
    /// Есть ли сеть; `None` — служба сети ещё не сказала.
    online: Option<bool>,
    /// Что выбрал человек: название, страна, координаты (их может не быть) и номер службы погоды.
    name: String,
    country: String,
    at: Option<Point>,
    source: usize,
    /// Координаты, которые нашли сами по названию: чтобы не спрашивать справочник каждый час.
    found: Option<Point>,
    /// Последний прогноз, когда и от какой службы он получен.
    report: Option<(weather_report, u32, usize)>,
    state: u32,
    /// Когда спрашивать, мс, и следующая пауза, если не ответят.
    next: u64,
    retry: u64,
    /// Прогноз сейчас спрашивают; и спрашивают для того, что выбрано сейчас, а не для прежнего места.
    asking: bool,
    stale: bool,
    /// Кто ждёт ответа справочника: ответы приходят в том же порядке, что и вопросы.
    seekers: Vec<Request>,
    /// О каждой беде — одна строка в журнале.
    said: String,
}
fn now() -> u64 {
    os::clock_us() / 1000
}
/// «46.07,11.12» → координаты.
fn point(text: &str) -> Option<Point> {
    let (latitude, longitude) = text.split_once(',')?;
    let read = |text: &str, most: f64| {
        text.trim().parse::<f64>().ok().filter(|value| value.abs() <= most).map(|value| (value * 10000.0 + if value < 0.0 { -0.5 } else { 0.5 }) as i32)
    };
    Some(Point { latitude: read(latitude, 90.0)?, longitude: read(longitude, 180.0)? })
}
impl Weather {
    fn text(&self, key: &str) -> String {
        self.settings.get(key).unwrap_or_default().trim().into()
    }
    fn turn(&mut self, state: u32) {
        self.state = state;
        self.watchers.tell(WEATHER_CHANGED, [state, 0, 0, 0]);
    }
    fn soon(&mut self) {
        (self.next, self.retry) = (0, *RETRY.start());
    }
    /// Настройки сменили: другое место или другая служба погоды — прежний прогноз больше не годится.
    fn choose(&mut self) {
        let (name, country, at) = (self.text("weather.place"), self.text("weather.country"), point(&self.text("weather.at")));
        let key = self.text("weather.source");
        let source = SOURCES.iter().position(|source| source.key == key).unwrap_or(0);
        if (&name, &country, at, source) == (&self.name, &self.country, self.at, self.source) {
            return;
        }
        if (&name, &country, at) != (&self.name, &self.country, self.at) {
            self.found = None;
        }
        (self.name, self.country, self.at, self.source) = (name, country, at, source);
        (self.report, self.stale) = (None, self.asking);
        // Место — это три настройки, и меняют их одну за другой. Спросить сразу значило бы спросить о половине нового места:
        // ждём треть секунды тишины.
        (self.next, self.retry) = (now() + SETTLE, *RETRY.start());
        self.turn(if self.placed() { WEATHER_WAITING } else { WEATHER_NO_PLACE });
    }
    /// Место выбрано: есть координаты или хотя бы название, по которому их найти.
    fn placed(&self) -> bool {
        self.at.is_some() || !self.name.is_empty()
    }
    /// Пора ли спрашивать прогноз.
    fn begin(&mut self) {
        if self.online != Some(true) || !self.placed() || self.asking || now() < self.next {
            return;
        }
        // Который час, нужен только службе погоды, которая сама не говорит время места. Служба часов могла запуститься позже нас.
        if self.clock.is_none() {
            self.clock = Clock::open().ok();
        }
        let time = self.clock.as_ref().and_then(Clock::now);
        let clocks = Clocks { now: time.map_or(0, |time| time.seconds), zone: time.map_or(0, |time| time.zone) };
        (self.asking, self.stale) = (true, false);
        ASKING.give(Job::Forecast { source: self.source, at: self.at.or(self.found), name: self.name.clone(), country: self.country.clone(), clocks });
    }
    fn say(&mut self, line: String) {
        if line != self.said {
            warn!("{line}");
        }
        self.said = line;
    }
    fn finish(&mut self, done: Done) {
        match done {
            Done::Found(found) => {
                if self.seekers.is_empty() {
                    return;
                }
                let request = self.seekers.remove(0);
                let _ = match found {
                    Ok(places) => request.reply(0, [places.len() as u32, 0, 0, 0], bytes_of(&places[..])),
                    Err(why) => {
                        self.say(format!("the list of places: {why}"));
                        request.refuse(Error::IO)
                    }
                };
            }
            Done::Forecast { source, at, report } => {
                self.asking = false;
                if self.stale {
                    self.soon(); // пока спрашивали, человек выбрал другое: этот ответ уже не о том
                    return;
                }
                if self.at.is_none() {
                    self.found = at;
                }
                let good = report.is_ok();
                match report {
                    Ok(mut report) => {
                        sources::put(&mut report.place, &self.name);
                        let seconds = self.clock.as_ref().and_then(Clock::now).map_or(0, |time| time.seconds);
                        if self.report.is_none() {
                            info!("the forecast for {} comes from {}", self.name, SOURCES[source].title);
                        }
                        self.report = Some((report, seconds, source));
                        self.said.clear();
                    }
                    Err(Trouble::Refused(404)) if at.is_none() => self.say(format!("no place is called {}", self.name)),
                    Err(why) => self.say(format!("{}: {why}", SOURCES[source].title)),
                }
                self.next = now() + if good { EVERY } else { self.retry };
                self.retry = if good { *RETRY.start() } else { (self.retry * 2).min(*RETRY.end()) };
                self.turn(if good { WEATHER_GOOD } else { WEATHER_SILENT });
            }
        }
    }
    fn serve(&mut self, mut request: Request, data: &[u8]) {
        let arg = request.arg();
        // Погода названа по месту, где стоит плата, а справочник мест — это поход в интернет. Программе с диска нужно право на сеть.
        if matches!(request.code(), WEATHER_NOW | WEATHER_FIND | WEATHER_REFRESH) && request.is_stranger() && !request.has_right("net") {
            let _ = request.refuse(Error::DENIED);
            return;
        }
        let _ = match request.code() {
            WEATHER_NOW => match &self.report {
                Some((report, when, source)) => request.reply(0, [self.state, *when, *source as u32, 0], bytes_of(core::slice::from_ref(report))),
                None => request.reply(0, [self.state, 0, self.source as u32, 0], &[]),
            },
            WEATHER_FIND => {
                let name = core::str::from_utf8(data).map(str::trim);
                // Язык ответа — две маленькие латинские буквы; что-то иное — по-английски.
                let letters = [arg[0] as u8, (arg[0] >> 8) as u8];
                let language = if letters.iter().all(u8::is_ascii_lowercase) { String::from_utf8_lossy(&letters).into_owned() } else { "en".into() };
                match name {
                    Ok(name) if !name.is_empty() && name.len() <= 80 => {
                        // Служба сети ещё не сказала, есть ли сеть, — пробуем: не выйдет, так ответим «справочник молчит».
                        if self.online == Some(false) {
                            request.refuse(Error::ABSENT)
                        } else if self.seekers.len() >= SEEKERS {
                            request.refuse(Error::FULL)
                        } else {
                            ASKING.give(Job::Find { name: name.into(), language });
                            self.seekers.push(request);
                            return;
                        }
                    }
                    _ => request.refuse(Error::BAD_VALUE),
                }
            }
            WEATHER_WATCH => match self.watchers.add(&mut request) {
                Ok(()) => request.reply(0, [0; 4], &[]),
                Err(why) => request.refuse(why),
            },
            WEATHER_REFRESH => {
                self.soon();
                request.reply(0, [0; 4], &[])
            }
            WEATHER_SOURCES => match SOURCES.get(arg[0] as usize) {
                Some(source) => {
                    let mut one = weather_source::default();
                    sources::put(&mut one.key, source.key);
                    sources::put(&mut one.title, source.title);
                    sources::put(&mut one.site, source.site);
                    request.reply(0, [SOURCES.len() as u32, 0, 0, 0], bytes_of(core::slice::from_ref(&one)))
                }
                None => request.refuse(Error::NOT_FOUND),
            },
            _ => request.refuse(Error::NO_OPERATION),
        };
    }
}

fn main() -> Result {
    let (settings, net) = (Settings::open()?, Net::open()?);
    let (calls, network) = (Port::serve("weather")?, Port::new()?);
    let news = News::new(&settings, &["weather."])?;
    ASKING.start(work)?;
    let _ = net.watch(&network);
    let mut it = Weather {
        settings,
        clock: Clock::open().ok(),
        watchers: Watchers::new(),
        online: None,
        name: String::new(),
        country: String::new(),
        at: None,
        source: 0,
        found: None,
        report: None,
        state: WEATHER_NO_PLACE,
        next: 0,
        retry: *RETRY.start(),
        asking: false,
        stale: false,
        seekers: Vec::new(),
        said: String::new(),
    };
    it.choose();
    let mut buffer = [0; 128];
    loop {
        for done in ASKING.take() {
            it.finish(done);
        }
        it.begin();
        let waits = it.online == Some(true) && it.placed() && !it.asking;
        let rest = if waits { Duration::from_millis(it.next.saturating_sub(now()) + 1) } else { FOREVER };
        let Ok((port, message)) = os::receive_any(&mut buffer, ASKING.pause(rest)) else { continue };
        if news.hears(&it.settings, port, &message) {
            it.choose();
            continue;
        }
        match message {
            Message::Request(request, data) if port == calls.id() => it.serve(request, data),
            // Служба сети перезапустилась — просим говорить нам о сети снова.
            Message::Gone(_) if port == network.id() => {
                let _ = net.watch(&network);
            }
            Message::Gone(client) => it.watchers.gone(client),
            Message::Event(event) if port == network.id() => {
                let online = event.arg[0] & NET_ONLINE != 0;
                if online && it.online != Some(true) && it.retry != *RETRY.start() {
                    it.soon(); // прошлый раз не вышло, а сеть вернулась — не ждать конца паузы
                }
                it.online = Some(online);
                if !online && !ASKING.busy() {
                    for request in it.seekers.drain(..) {
                        let _ = request.refuse(Error::ABSENT);
                    }
                }
            }
            Message::Event(_) | Message::Request(..) => {}
        }
    }
}
