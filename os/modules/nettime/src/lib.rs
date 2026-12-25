//! Служба nettime: берёт точное время у сервера в интернете и ставит часы ОС. Договор — `abi/nettime.h`.
//!
//! Часы сверяются раз в час. Никто не ответил — ещё раз через 5 секунд, потом через 10, 20 и так до четверти часа. Служба clock
//! перезапустилась и времени не знает — сверяем сразу. Серверы спрашивает отдельный поток: пока он ждёт ответа, служба отвечает на вызовы.
#![no_std]

mod sntp;

use core::time::Duration;
use os::{
    Call, Error, FOREVER, Message, Port, Request, Result, Service, Watchers,
    abi::*,
    alloc::{borrow::ToOwned, string::String, vec::Vec},
    info,
    net::Net,
    settings::Settings,
    warn,
    worker::Worker,
};

os::program!(main);

const SERVER: &str = "pool.ntp.org";
/// Мс между сверками; паузы, когда никто не ответил.
const EVERY: u64 = 3_600_000;
const RETRY: core::ops::RangeInclusive<u64> = 5_000..=900_000;

/// Кто ответил и поправка к счётчику ядра.
type Found = Option<(String, i64)>;
static ASKING: Worker<String, Found> = Worker::new();

/// Спросить серверы по очереди: их имена — через пробел.
fn work(names: String, tell: &dyn Fn(Found)) {
    let good = |name: &&str, shift: i64| {
        let fine = (os::clock_us() as i64 + shift) / 1_000_000 >= CLOCK_EARLIEST.into();
        if !fine {
            warn!("{name} sent an unusable time");
        }
        fine
    };
    let ask =
        |net: Net| names.split_whitespace().find_map(|name| sntp::ask(&net, name).filter(|&shift| good(&name, shift)).map(|shift| (name.to_owned(), shift)));
    tell(Net::open().ok().and_then(ask));
}

struct Nettime {
    settings: Settings,
    clock: Service,
    watchers: Watchers,
    on: bool,
    /// Есть ли сеть; `None` — служба сети ещё не сказала.
    online: Option<bool>,
    /// Когда сверять, мс, и следующая пауза, если никто не ответит.
    next: u64,
    retry: u64,
    /// Поставить время, даже если его ставил человек: он сам об этом попросил.
    asked: bool,
    waiting: Vec<Request>,
    said: bool,
    /// То, что говорит `NETTIME_STATE`.
    state: u32,
    when: u32,
    by: i32,
    server: String,
}
fn now() -> u64 {
    os::clock_us() / 1000
}
impl Nettime {
    fn soon(&mut self) {
        (self.next, self.retry) = (0, *RETRY.start());
    }
    fn choose(&mut self) {
        let on = !self.settings.get("nettime.on").is_ok_and(|on| on == "no");
        self.asked |= on && !self.on; // включили снова — значит, время из интернета нужнее поставленного рукой
        self.on = on;
        self.soon();
        self.turn(if !on {
            NETTIME_OFF
        } else if self.state == NETTIME_OFF {
            NETTIME_WAITING
        } else {
            self.state
        });
    }
    fn turn(&mut self, state: u32) {
        self.state = state;
        self.watchers.tell(NETTIME_CHANGED, [state, 0, 0, 0]);
    }
    /// Пора ли сверять.
    fn begin(&mut self) {
        let wanted = !self.waiting.is_empty() || self.on && now() >= self.next;
        if self.online == Some(true) && wanted && !ASKING.busy() {
            let names = self.settings.get("nettime.server").unwrap_or_default();
            ASKING.give(if names.trim().is_empty() { SERVER.into() } else { names });
        }
    }
    /// Серверы ответили — или нет.
    fn finish(&mut self, found: Found) {
        let good = found.is_some_and(|(server, shift)| self.set(server, shift));
        self.next = now() + if good { EVERY } else { self.retry };
        self.retry = if good { *RETRY.start() } else { (self.retry * 2).min(*RETRY.end()) };
        for request in self.waiting.drain(..) {
            let _ = if good { request.reply(0, [0; 4], &[]) } else { request.refuse(Error::IO) };
        }
        self.turn(if !self.on {
            NETTIME_OFF
        } else if good {
            NETTIME_GOOD
        } else {
            NETTIME_SILENT
        });
    }
    fn set(&mut self, server: String, shift: i64) -> bool {
        let asked = core::mem::take(&mut self.asked) || !self.waiting.is_empty();
        let was = self.clock.call(Call::new(CLOCK_GET)).map_or([0; 4], |answer| answer.ret);
        let time = os::clock_us() as i64 + shift;
        let (seconds, rest) = ((time / 1_000_000) as u32, (time % 1_000_000) as u32);
        let how = CLOCK_FROM_NETWORK | if asked { CLOCK_ASKED } else { 0 };
        match self.clock.call(Call::new(CLOCK_SET).args([seconds, rest, how, 0])) {
            Err(Error::DENIED) => return true, // время поставил человек: ему виднее
            Err(_) => return false,
            Ok(_) => {}
        }
        let by = time - (i64::from(was[0]) * 1_000_000 + i64::from(was[1]));
        self.by = if was[3] == CLOCK_UNKNOWN { 0 } else { (by / 1000).clamp(i32::MIN.into(), i32::MAX.into()) as i32 };
        if !core::mem::replace(&mut self.said, true) {
            info!("time taken from {server}");
        }
        (self.when, self.server) = (seconds, server);
        true
    }
    fn serve(&mut self, mut request: Request) {
        let _ = match request.code() {
            NETTIME_STATE => request.reply(0, [self.state, self.when, self.by as u32, 0], self.server.as_bytes()),
            NETTIME_SYNC if !request.has_right("clock") => request.refuse(Error::DENIED),
            NETTIME_SYNC if self.online == Some(false) => request.refuse(Error::ABSENT),
            NETTIME_SYNC if self.waiting.len() >= 16 => request.refuse(Error::FULL),
            NETTIME_SYNC => {
                self.waiting.push(request);
                return;
            }
            NETTIME_WATCH => match self.watchers.add(&mut request) {
                Ok(()) => request.reply(0, [0; 4], &[]),
                Err(why) => request.refuse(why),
            },
            _ => request.refuse(Error::NO_OPERATION),
        };
    }
}

fn main() -> Result {
    let (settings, clock, net) = (Settings::open()?, Service::open("clock")?, Net::open()?);
    let (calls, news, changes, ticks) = (Port::serve("nettime")?, Port::new()?, Port::new()?, Port::new()?);
    ASKING.start(work)?;
    let _ = (net.watch(&news), settings.watch("nettime.", &changes), clock.watch(CLOCK_WATCH, &[], &ticks));
    let mut it = Nettime {
        settings,
        clock,
        watchers: Watchers::new(),
        on: true,
        online: None,
        next: 0,
        retry: *RETRY.start(),
        asked: false,
        waiting: Vec::new(),
        said: false,
        state: NETTIME_WAITING,
        when: 0,
        by: 0,
        server: String::new(),
    };
    it.choose();
    loop {
        for found in ASKING.take() {
            it.finish(found);
        }
        it.begin();
        let rest = if it.on && it.online == Some(true) { Duration::from_millis(it.next.saturating_sub(now()) + 1) } else { FOREVER };
        let Ok((port, message)) = os::receive_any(&mut [], ASKING.pause(rest)) else { continue };
        match message {
            Message::Request(request, _) if port == calls.id() => it.serve(request),
            // Служба, о чьих событиях мы просили, перезапустилась — просим снова.
            Message::Gone(_) if port == news.id() => {
                let _ = net.watch(&news);
            }
            Message::Gone(_) if port == changes.id() => {
                let _ = it.settings.watch("nettime.", &changes);
                it.choose();
            }
            Message::Gone(_) if port == ticks.id() => {
                let _ = it.clock.watch(CLOCK_WATCH, &[], &ticks);
                it.soon(); // часы времени не помнят
            }
            Message::Gone(client) => it.watchers.gone(client),
            Message::Event(event) if port == news.id() => {
                let online = event.arg[0] & NET_ONLINE != 0;
                if online && it.online != Some(true) && it.retry != *RETRY.start() {
                    it.soon(); // прошлый раз не вышло, а сеть вернулась — не ждать конца паузы
                }
                it.online = Some(online);
                if !online && !ASKING.busy() {
                    for request in it.waiting.drain(..) {
                        let _ = request.refuse(Error::ABSENT);
                    }
                }
            }
            Message::Event(_) if port == changes.id() => it.choose(),
            Message::Event(_) | Message::Request(..) => {}
        }
    }
}
