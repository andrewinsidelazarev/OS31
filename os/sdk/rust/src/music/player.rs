//! Проигрыватель: ему говорят, что играть, а он сам читает, играет и считает время — в своём потоке.
use super::{
    About, From, Song,
    radio::{Caught, Coming, Radio, Wish, Words},
    sink::{Card, RESERVE, Sink, Stream},
};
use crate::{Bell, Error, Message, Mutex, Port, Result, Service, abi::*, playlist, spectrum, spectrum::Spectrum, thread};
use alloc::{collections::VecDeque, string::String, sync::Arc, vec, vec::Vec};
use core::time::Duration;

/// Эфир начинаем и продолжаем после обрыва, когда звука наперёд набралось столько миллисекунд: иначе он тут же прервался бы снова.
const ENOUGH: u64 = 1000;
/// Столько ждём очередной кусок эфира: приказы человека ждать не должны.
const MOMENT: Duration = Duration::from_millis(50);
/// За столько миллисекунд до конца песни начинаем скачивать следующую, если она по ссылке.
const EARLY: u32 = 30_000;

/// Что сыграть.
#[derive(Clone)]
pub struct Order {
    /// Номер, под которым программа узнает её в [`State`]. Какой — решает она сама.
    pub id: u32,
    pub from: From,
    /// Которая песня файла, с нуля (`None` — главная), и с какой миллисекунды.
    pub song: Option<u32>,
    pub at: u32,
    /// Открыть, но не играть, пока не скажут.
    pub paused: bool,
}
impl Order {
    pub fn file(id: u32, path: &str) -> Order {
        Order { id, from: From::File(path.into()), song: None, at: 0, paused: false }
    }
    /// Песня или станция по ссылке `http://` или `https://`. Файл скачается в память и заиграет, как с диска; место и номер песни тоже можно назвать.
    pub fn net(id: u32, url: &str) -> Order {
        Order { from: From::Net(url.into()), ..Order::file(id, "") }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Nothing,
    /// Файл ищут и разбирают или отдают карте: звука ещё нет.
    Opening,
    Playing,
    Paused,
    /// Доиграла до конца, а следующей не дали.
    Ended,
    Failed(Error),
}
/// Что происходит сейчас.
#[derive(Clone)]
pub struct State {
    pub phase: Phase,
    /// Номер песни из [`Order`]: той, которую слышно, а не той, которую уже читают наперёд.
    pub id: u32,
    pub about: Option<Arc<About>>,
    /// Файл обложки из этой песни.
    pub cover: Option<Arc<Vec<u8>>>,
    /// На какой миллисекунде.
    pub at: u32,
    /// На какой карте Evo она звучит: `EVO_CARD_...`; 0 — не на карте, а там же, где остальной звук.
    pub card: u32,
}

enum Do {
    Open(Order),
    Next(Option<Order>),
    Pause(bool),
    /// Куда и которая это по счёту перемотка.
    Seek(u32, u32),
    Turn(u32),
    Level(u32),
    Even(bool),
    Route(u32),
    Cards(u32),
    Retry(bool),
    Stop,
    Quit,
}
/// Песня, которая уже ушла в поток звука: с какого места потока она началась и какая это была миллисекунда. Место у звука — кадр, у карты
/// Evo — миллисекунда (`sink.rs`).
#[derive(Clone)]
struct Part {
    id: u32,
    about: Arc<About>,
    cover: Option<Arc<Vec<u8>>>,
    start: u64,
    base: u32,
}
struct Now {
    phase: Phase,
    /// Чего ждём, пока песня открывается.
    id: u32,
    parts: Vec<Part>,
    /// Единиц места в секунде.
    rate: u32,
    /// Докуда уже прозвучало, когда это узнали и сколько всего отдано.
    heard: u64,
    clock: u64,
    given: u64,
    /// Просили перемотать: которая это просьба и куда. Поток песни ещё не взялся за неё, а время показываем уже новое.
    aim: Option<(u32, u32)>,
    /// С какой миллисекунды начнётся песня, которая открывается, или оттуда же — если её не вышло открыть.
    place: u32,
    seeks: u32,
    /// Последний ответ службы и с какой скоростью идёт наше время после него: 1000 — вровень с часами.
    told: u64,
    pace: i64,
}
impl Now {
    /// Какое место потока звучит в этот миг. Служба говорит это раз в несколько сотых секунды, а между ответами считаем по часам.
    fn frame(&self) -> u64 {
        let rate = u64::from(self.rate);
        // Пока служба не назвала ни одного кадра, не прозвучало ничего: звук ещё в пути.
        let since = if self.phase == Phase::Playing && self.told > 0 { crate::clock_us().saturating_sub(self.clock).min(500_000) } else { 0 };
        (self.heard + since * self.pace as u64 * rate / 1_000_000_000).min(self.given)
    }
    /// Дальше считаем от этого мига: сейчас сменится что-то, от чего зависит счёт.
    fn hold(&mut self) {
        (self.heard, self.clock) = (self.frame(), crate::clock_us());
    }
    /// Служба ответила, что звучит кадр `units`. Ответ неточен: наушники и карта сообщают о себе порциями, и он то обгоняет наш
    /// счёт, то отстаёт на сотую секунды. Взять его как есть — время на экране дёргалось бы назад. Поэтому малую разницу
    /// нагоняем за полсекунды: наше время идёт чуть быстрее или чуть медленнее. Большая — настоящий скачок, его и показываем.
    fn hear(&mut self, units: u64) {
        if units == self.told {
            return; // карта говорит реже, чем мы спрашиваем: пока ответ прежний, время идёт по часам
        }
        let (first, rate) = (self.told == 0, i64::from(self.rate.max(1)));
        self.hold();
        self.told = units;
        let ahead = units as i64 - self.heard as i64;
        if first || ahead.abs() > rate / 5 {
            (self.heard, self.pace) = (units, 1000);
        } else {
            self.pace = 1000 + (ahead * 2000 / rate).clamp(-250, 250);
        }
    }
    fn part(&self) -> Option<&Part> {
        let frame = self.frame();
        self.parts.iter().rev().find(|part| part.start <= frame).or(self.parts.first())
    }
    /// На какой миллисекунде эта песня.
    fn at(&self, part: &Part) -> u32 {
        let passed = self.frame().saturating_sub(part.start) * 1000 / u64::from(self.rate.max(1));
        let at = part.base + passed as u32;
        if part.about.length > 0 { at.min(part.about.length) } else { at }
    }
}
/// Последние секунды звука: по ним рисуют спектр. Место отсчёта — остаток от деления номера его кадра на длину.
#[derive(Default)]
struct Trace {
    sound: Vec<i16>,
    /// Громкость голосов и место потока, с которого она такая.
    levels: VecDeque<(u64, music_levels)>,
}
impl Trace {
    /// Оставить громкость, которая слышна на этом месте потока, и всё, что ещё впереди. Место у потока одно на все песни, поэтому
    /// записи прошлой песни уходят сами, когда начинается следующая.
    fn pass(&mut self, frame: u64) {
        while self.levels.get(1).is_some_and(|(place, _)| *place <= frame) {
            self.levels.pop_front();
        }
    }
}

struct Shared {
    orders: Mutex<Vec<Do>>,
    bell: Arc<Bell>,
    now: Mutex<Now>,
    trace: Mutex<Trace>,
    /// Что известно о ссылке, которую открываем.
    coming: Mutex<Coming>,
}

pub struct Player {
    shared: Arc<Shared>,
    thread: Option<thread::Thread<()>>,
    spectrum: Mutex<Option<Spectrum>>,
}
impl Player {
    /// `title` — что играет, для человека: так поток назван в списке громкостей.
    pub fn new(title: &str) -> Result<Player> {
        let now =
            Now { phase: Phase::Nothing, id: 0, parts: Vec::new(), rate: 0, heard: 0, clock: 0, given: 0, aim: None, place: 0, seeks: 0, told: 0, pace: 1000 };
        let shared = Arc::new(Shared {
            orders: Mutex::new(Vec::new()),
            bell: Arc::new(Bell::new()),
            now: Mutex::new(now),
            trace: Mutex::new(Trace::default()),
            coming: Mutex::new(Coming::Unknown),
        });
        let mut engine = Engine::new(shared.clone(), title)?;
        // Выше всех окон: песня важнее того, как быстро перерисуется список. У потоков с таким приоритетом и счёт времени свой: сколько бы
        // программа ни рисовала, на ступень звука это не влияет.
        let thread = thread::spawn(24 * 1024, 9, move || engine.run())?;
        Ok(Player { shared, thread: Some(thread), spectrum: Mutex::new(None) })
    }
    fn tell(&self, order: Do) {
        self.shared.orders.lock().push(order);
        self.shared.bell.ring();
    }
    /// Играть это вместо того, что звучит.
    pub fn open(&self, order: Order) {
        self.tell(Do::Open(order));
    }
    /// Что пойдёт следом, без паузы: её откроют, когда нынешняя будет дочитана. `None` — ничего. Говорить нужно, только когда следующая сменилась:
    /// прежняя могла быть уже открыта, и ради новой её закроют.
    pub fn next(&self, order: Option<Order>) {
        self.tell(Do::Next(order));
    }
    pub fn pause(&self, paused: bool) {
        self.tell(Do::Pause(paused));
    }
    /// Время в [`State`] — уже там, куда просили, хотя поток песни возьмётся за перемотку чуть позже.
    pub fn seek(&self, ms: u32) {
        let number = {
            let mut now = self.shared.now.lock();
            let Some(length) = now.part().filter(|part| part.about.can_seek).map(|part| part.about.length) else { return };
            now.seeks += 1;
            now.aim = Some((now.seeks, if length > 0 { ms.min(length) } else { ms }));
            now.seeks
        };
        self.tell(Do::Seek(ms, number));
    }
    /// Другая песня того же файла.
    pub fn turn(&self, song: u32) {
        self.tell(Do::Turn(song));
    }
    /// Громкость, от 0 до 100.
    pub fn level(&self, level: u32) {
        self.tell(Do::Level(level.min(100)));
    }
    /// Нормализатор: сводить ли громкость песен к одной. Сначала включён. Работает со всем, что играет сама ОС; песню на карте Evo не меняет: её
    /// звук делают микросхемы.
    pub fn even(&self, on: bool) {
        self.tell(Do::Even(on));
    }
    /// На какой выход играть: его номер из `sound::outputs()`; 0 — туда же, куда весь звук ОС.
    pub fn route(&self, output: u32) {
        self.tell(Do::Route(output));
    }
    /// На каких картах Evo можно играть их музыку: `EVO_CARD_...`, сразу все разрешённые. Остальная музыка — и вся, если карту не взять, —
    /// звучит как обычно. Песня, что играет сейчас, перейдёт на новое место на той же миллисекунде.
    pub fn cards(&self, cards: u32) {
        self.tell(Do::Cards(cards));
    }
    /// Песня не заиграла или оборвалась (`Phase::Failed`), а теперь то, чего ей не хватило, — диск, карта — вернулось. Ещё раз, с того же места.
    /// `paused` — открыть, но не играть, пока не скажут; стояла на паузе — на ней и останется.
    pub fn retry(&self, paused: bool) {
        self.tell(Do::Retry(paused));
    }
    pub fn stop(&self) {
        self.tell(Do::Stop);
    }
    pub fn state(&self) -> State {
        let now = self.shared.now.lock();
        match now.part() {
            Some(part) => {
                let card = if part.about.sample == 0 { part.about.cards } else { 0 };
                let at = now.aim.map_or_else(|| now.at(part), |(_, at)| at);
                State { phase: now.phase, id: part.id, about: Some(part.about.clone()), cover: part.cover.clone(), at, card }
            }
            None => State { phase: now.phase, id: now.id, about: None, cover: None, at: now.place, card: 0 },
        }
    }
    /// Песня по ссылке ещё открывается: станция это или файл, и сколько его уже скачано.
    pub fn coming(&self) -> Coming {
        *self.shared.coming.lock()
    }
    /// Громкость частот того, что звучит в этот миг: по числу на столбик, слева низкие. Для музыки микросхем есть [`voices`](Self::voices).
    pub fn bars(&self, bars: &mut [u8]) {
        let (frame, rate) = {
            let now = self.shared.now.lock();
            if now.phase != Phase::Playing {
                return bars.fill(0);
            }
            (now.frame(), now.rate)
        };
        let mut sound = [0.0; spectrum::WINDOW];
        {
            let trace = self.shared.trace.lock();
            let long = trace.sound.len() as u64;
            if long == 0 || rate == 0 {
                return bars.fill(0);
            }
            // Последние отсчёты до этого кадра; звука было меньше — впереди остаётся тишина. Отсчёты лежат по кругу: место первого
            // считаем делением, а дальше просто идём подряд.
            let count = (spectrum::WINDOW as u64).min(frame).min(long);
            let mut place = ((frame - count) % long) as usize;
            for to in &mut sound[spectrum::WINDOW - count as usize..] {
                *to = f32::from(trace.sound[place]) * (1.0 / 32768.0);
                place = if place + 1 == trace.sound.len() { 0 } else { place + 1 };
            }
        }
        self.spectrum.lock().get_or_insert_default().bars(&sound, rate, bars);
    }
    /// Громкость голосов в этот миг. Ответ — сколько их; 0 — у этой музыки их нет.
    pub fn voices(&self, to: &mut [u8]) -> usize {
        let (frame, phase) = {
            let now = self.shared.now.lock();
            if now.part().is_none_or(|part| part.about.voices == 0) {
                return 0;
            }
            (now.frame(), now.phase)
        };
        let mut trace = self.shared.trace.lock();
        trace.pass(frame);
        let Some((_, levels)) = trace.levels.front() else { return 0 };
        let count = to.len().min(levels.count.into());
        to[..count].copy_from_slice(&levels.level[..count]);
        if phase != Phase::Playing {
            to[..count].fill(0);
        }
        count
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.tell(Do::Quit);
        self.thread = None; // ждём, пока поток кончится
    }
}

struct Engine {
    shared: Arc<Shared>,
    title: String,
    audio: Arc<Service>,
    /// Сюда служба говорит, что звук перешёл на другой выход.
    moved: Port,
    sink: Option<Sink>,
    /// Песня, которую сейчас читаем, и как её заказали. Прошлая, пока её ещё слышно, — в `before`.
    song: Option<Song>,
    from: Option<Order>,
    before: Option<Order>,
    next: Option<Order>,
    /// Следующей нужен другой поток, а прежний ещё доигрывает: начнём, когда он опустеет.
    later: Option<Part>,
    /// Прочитано, но ещё не отдано: сами отсчёты или записи и сколько байтов из них уже ушло.
    piece: Vec<u8>,
    gone: usize,
    /// Песня дочитана.
    read: bool,
    /// Следующая не открылась: скажем об этом, когда доиграет нынешняя.
    trouble: Option<(u32, Error)>,
    paused: bool,
    level: u32,
    /// Нормализатор включён.
    even: bool,
    route: u32,
    /// Разрешённые карты Evo. Нынешнюю песню карта не взяла — `barred`: играем её звуком.
    cards: u32,
    barred: bool,
    /// Поток, который несёт байты из сети — станцию или файл, — и что станция о себе говорит.
    radio: Option<Radio>,
    /// Такой же поток качает наперёд следующую песню. Она скачана — `fetched`: осталось пустить её в звук.
    ahead: Option<(Wish, Radio)>,
    fetched: Option<Song>,
    words: Words,
    /// Потоки оставленных станций: они кончаются сами, но память под них нужна до последнего мига.
    left: Vec<thread::Thread<()>>,
    /// Запаса эфира нет: поток звука стоит, пока он не наберётся.
    thirsty: bool,
}
impl Engine {
    /// Как часто смотреть, сколько прозвучало.
    const REST: Duration = Duration::from_millis(40);

    fn new(shared: Arc<Shared>, title: &str) -> Result<Engine> {
        Ok(Engine {
            shared,
            title: title.into(),
            audio: Arc::new(Service::open("audio")?),
            moved: Port::new()?,
            sink: None,
            song: None,
            from: None,
            before: None,
            next: None,
            later: None,
            piece: Vec::new(),
            gone: 0,
            read: false,
            trouble: None,
            paused: false,
            level: 100,
            even: true,
            route: 0,
            cards: 0,
            barred: false,
            radio: None,
            ahead: None,
            fetched: None,
            words: Words::default(),
            left: Vec::new(),
            thirsty: false,
        })
    }
    fn run(&mut self) {
        loop {
            let heard = self.shared.bell.count();
            let mut orders = core::mem::take(&mut *self.shared.orders.lock());
            // Человек быстро листает песни: открывать нужно только последнюю.
            if let Some(last) = orders.iter().rposition(|order| matches!(order, Do::Open(_) | Do::Stop | Do::Quit)) {
                let mut at = 0;
                orders.retain(|order| {
                    at += 1;
                    at > last || matches!(order, Do::Level(_) | Do::Even(_) | Do::Route(_) | Do::Cards(_))
                });
            }
            // Стрелку держат — просьб перемотать накопилось много: нужна только последняя.
            if let Some(last) = orders.iter().rposition(|order| matches!(order, Do::Seek(..))) {
                let mut at = 0;
                orders.retain(|order| {
                    at += 1;
                    at > last || !matches!(order, Do::Seek(..))
                });
            }
            let mut done = Ok(Duration::ZERO);
            for order in orders {
                if let Do::Quit = order {
                    return self.stop();
                }
                done = done.and_then(|_| self.obey(order).map(|()| Duration::ZERO));
            }
            let wait = done.and_then(|_| self.step()).or_else(|why| self.again(why)).unwrap_or_else(|why| {
                self.fail(why);
                crate::FOREVER
            });
            if wait > Duration::ZERO {
                self.shared.bell.wait(heard, wait);
            }
        }
    }
    fn obey(&mut self, order: Do) -> Result {
        match order {
            Do::Open(order) => self.open(order),
            Do::Next(order) => {
                self.back_from_next()?;
                self.next = order;
                // Качали другую — она уже не нужна.
                if self.ahead.as_ref().is_some_and(|(wish, _)| self.wish(self.next.as_ref()).as_ref() != Some(wish)) {
                    self.leave_ahead();
                }
                Ok(())
            }
            Do::Pause(paused) => self.pause(paused),
            Do::Seek(ms, number) => self.seek(ms, number),
            Do::Turn(song) => self.turn(song),
            Do::Level(level) => {
                self.level = level;
                if let Some(sink) = &self.sink {
                    let _ = sink.level(level);
                }
                Ok(())
            }
            Do::Even(on) => self.set_even(on),
            Do::Route(output) => {
                self.route = output;
                if let Some(Sink::Sound(stream)) = &self.sink {
                    stream.route(output);
                }
                Ok(())
            }
            Do::Cards(cards) => self.set_cards(cards),
            Do::Retry(paused) => self.retry(paused),
            Do::Stop | Do::Quit => {
                self.stop();
                Ok(())
            }
        }
    }

    /// Следом теперь пойдёт другая, а прежняя следующая уже открыта, хотя до неё ещё не дошли. Возвращаемся к той, которую слышно: иначе песня,
    /// убранная из списка, всё равно заиграла бы.
    fn back_from_next(&mut self) -> Result {
        let (heard, can_seek) = {
            let now = self.shared.now.lock();
            now.part().map_or((None, false), |part| (Some(part.id), part.about.can_seek))
        };
        if self.radio.is_some() || heard.is_none() || self.before.as_ref().map(|before| before.id) != heard {
            return Ok(());
        }
        let waits = self.later.take().is_some();
        if self.trouble.take().is_some() || waits {
            // Нынешняя отдана вся, ей осталось дозвучать.
            (self.from, self.song, self.read) = (self.before.take(), None, true);
        } else if let Some(at) = self.here().filter(|_| can_seek) {
            self.jump(at)?; // начало следующей уже лежит в запасе за нынешней: читаем нынешнюю с этого места заново
        }
        Ok(())
    }

    // ---- Поток звука ----

    fn close_sink(&mut self) {
        self.sink = None;
        self.forget();
    }
    /// Всё прочитанное и отданное больше не нужно: счёт места в потоке начинается с нуля. Песня, которую было слышно, пока остаётся — на том
    /// же месте, но время её стоит: иначе между старым потоком и новым программа увидела бы пустоту и ноль.
    fn forget(&mut self) {
        self.piece.clear();
        self.gone = 0;
        {
            let mut now = self.shared.now.lock();
            let still = now.part().map(|part| Part { start: 0, base: now.at(part), ..part.clone() });
            now.parts = still.into_iter().collect();
            (now.heard, now.given, now.told, now.pace, now.clock) = (0, 0, 0, 1000, crate::clock_us());
        }
        let mut trace = self.shared.trace.lock();
        trace.sound.fill(0);
        trace.levels.clear();
    }
    /// Замолчать, но поток не закрывать.
    fn hush(&mut self) {
        // Поток мог пропасть вместе со службой, а карта — вместе с Evo: тогда для следующей песни откроем новый.
        if self.sink.as_mut().is_some_and(|sink| sink.flush().is_err()) {
            self.sink = None;
        }
        self.forget();
        (self.read, self.trouble, self.later) = (false, None, None);
    }
    /// Узнать, докуда уже прозвучало. `true` — всё отданное.
    fn look(&self) -> Result<bool> {
        let Some(sink) = &self.sink else { return Ok(true) };
        let heard = sink.heard()?;
        self.shared.now.lock().hear(heard.units);
        Ok(heard.over)
    }
    /// Песня пошла в поток: `part` встаёт после всего, что уже отдано.
    fn attach(&mut self, part: Part) {
        if let Some(Sink::Sound(stream)) = &mut self.sink {
            stream.song(self.even, (part.id, part.about.song), part.about.can_level);
        }
        let mut now = self.shared.now.lock();
        now.hold();
        let start = now.given;
        if start == 0 {
            now.parts.clear(); // поток новый: всё, что было до него, уже не звучит
        }
        now.parts.push(Part { start, ..part });
        if now.parts.len() > 4 {
            now.parts.remove(0);
        }
        now.rate = self.sink.as_ref().map_or(0, Sink::rate);
        now.phase = if self.loading() { Phase::Opening } else { self.sounding() };
    }
    fn sounding(&self) -> Phase {
        if self.paused { Phase::Paused } else { Phase::Playing }
    }
    /// Песня уже идёт к карте, но ещё не звучит: General Sound сначала получает весь файл. Или эфир копит запас.
    fn loading(&self) -> bool {
        self.thirsty || self.sink.as_ref().is_some_and(Sink::loading)
    }
    /// Поток под эту песню: прежний, если он годится, или новый. Прежний к этому времени пуст. `same` — это та же песня с другого места: ей
    /// прежний годится всегда.
    fn sink_for(&mut self, about: &About, same: bool) -> Result {
        if self.sink.as_ref().is_none_or(|sink| !same && !sink.suits(about)) {
            self.close_sink();
            let sink = if about.sample == 0 {
                Sink::Card(Card::open(about, self.level)?)
            } else {
                let stream = Stream::open(&self.audio, about, &self.title, &self.moved)?;
                stream.level(self.level)?;
                if self.route != 0 {
                    stream.route(self.route);
                }
                Sink::Sound(stream)
            };
            // Помним на полсекунды больше запаса: спектр смотрит немного назад. У записей для карты спектра нет.
            let long = if about.sample == 0 { 0 } else { about.rate as usize * (RESERVE as usize + 500) / 1000 };
            self.shared.trace.lock().sound = vec![0; long];
            self.sink = Some(sink);
        }
        self.unplugged(); // старые вести — о том, что уже прошло
        let still = self.paused || self.thirsty;
        self.sink.as_mut().map_or(Ok(()), |sink| sink.pause(still))
    }
    /// Пустить открытую песню. Карту не взять — её занял другой, или Evo выключили — значит, играем ту же песню звуком.
    fn go(&mut self, part: Part, same: bool) -> Result {
        let part = match self.sink_for(&part.about, same) {
            Err(_) if part.about.sample == 0 => {
                self.barred = true;
                if let Some(from) = &mut self.from {
                    from.at = part.base;
                }
                let Some(part) = self.begin()? else { return Ok(()) };
                self.sink_for(&part.about, false)?;
                part
            }
            done => done.map(|()| part)?,
        };
        self.attach(part);
        Ok(())
    }
    /// Пропал ли с прошлого раза выход, на котором звучало: выключились наушники.
    fn unplugged(&self) -> bool {
        let (mut buffer, mut lost) = ([0; 16], false);
        while let Ok(message) = self.moved.receive(&mut buffer, Duration::ZERO) {
            lost |= matches!(message, Message::Event(event) if event.code == AUDIO_EV_MOVED && event.arg[1] == 1);
        }
        lost
    }

    // ---- Приказы ----

    fn open(&mut self, order: Order) -> Result {
        // Прежняя смолкает сразу: человек уже выбрал другую.
        self.leave_radio();
        self.hush();
        (self.song, self.before, self.next, self.paused, self.barred) = (None, None, None, order.paused, false);
        {
            let mut now = self.shared.now.lock();
            (now.phase, now.id, now.aim, now.place) = (Phase::Opening, order.id, None, order.at);
            now.parts.clear();
        }
        let net = matches!(order.from, From::Net(_));
        self.from = Some(order);
        if self.paused && net {
            self.leave_ahead();
            self.shared.now.lock().phase = Phase::Paused; // эфир не ждёт, а песню качать пока незачем: пойдём в сеть, когда скажут играть
            return Ok(());
        }
        let part = self.begin()?;
        // Файл открывался, может быть, секунды, и за это время могли нажать паузу: тогда песня не должна и зазвучать.
        if let Some(paused) = self.shared.orders.lock().iter().rev().find_map(|order| if let Do::Pause(paused) = order { Some(*paused) } else { None }) {
            self.paused = paused;
        }
        self.leave_ahead(); // наперёд могли качать другую
        part.map_or(Ok(()), |part| self.go(part, false))
    }

    // ---- Музыка по ссылке ----

    fn leave_radio(&mut self) {
        self.left.retain(|thread| !thread.finished());
        self.left.extend(self.radio.take().map(Radio::leave));
        (self.words, self.thirsty) = (Words::default(), false);
    }
    fn leave_ahead(&mut self) {
        self.left.extend(self.ahead.take().map(|(_, radio)| radio.leave()));
        self.fetched = None;
    }
    /// Что искать в сети, чтобы сыграть этот заказ наперёд. `None` — он не по ссылке.
    fn wish(&self, order: Option<&Order>) -> Option<Wish> {
        let Some(Order { from: From::Net(url), song, .. }) = order else { return None };
        Some(Wish { url: url.clone(), song: *song, cards: self.cards, ahead: true })
    }
    /// Песня скоро кончится, а следующая — по ссылке: пусть качается, пока звучит эта. Тогда между ними не будет тишины.
    fn look_ahead(&mut self) -> Result {
        if self.ahead.is_some() || self.radio.is_some() {
            return Ok(());
        }
        let Some(wish) = self.wish(self.next.as_ref()).filter(|wish| !playlist::is_station(&wish.url)) else { return Ok(()) };
        let soon = || {
            let now = self.shared.now.lock();
            now.part().is_some_and(|part| part.about.length > 0 && now.at(part) + EARLY >= part.about.length)
        };
        // Не хватило памяти — не беда: звучит другая песня, и обрывать её незачем. Попросим ещё раз, а не выйдет — в свою очередь.
        if (self.read || soon())
            && let Ok(radio) = Radio::new(wish.clone(), self.shared.bell.clone())
        {
            self.ahead = Some((wish, radio));
        }
        Ok(())
    }
    /// Скачана ли уже песня для этого заказа. Да — она в `fetched`.
    fn take_ahead(&mut self, order: &mut Order) -> bool {
        let wish = self.wish(Some(order));
        if self.ahead.as_ref().is_none_or(|(ours, radio)| Some(ours) != wish.as_ref() || !radio.ready()) {
            return false;
        }
        let Some(Ok(Caught::File(song, ours))) = self.ahead.as_ref().and_then(|(_, radio)| radio.tuned()) else { return false };
        self.leave_ahead();
        self.keep(order, song, ours);
        true
    }
    /// Файл по ссылке скачан. Небольшой остаётся у нас: заново открывать его будем уже из памяти.
    fn keep(&mut self, order: &mut Order, song: Song, ours: Option<(String, Arc<Vec<u8>>)>) {
        if let Some((name, data)) = ours {
            order.from = From::Memory(name, data);
        }
        self.fetched = Some(song);
    }
    /// Играет станция — или по ссылке ещё неизвестно что: такое на паузу не ставят, а закрывают.
    fn on_air(&self) -> bool {
        matches!(&self.from, Some(Order { from: From::Net(_), .. })) && self.song.as_ref().is_none_or(|song| song.about.live)
    }
    /// Настроиться на ту же станцию заново.
    fn tune(&mut self) -> Result {
        let Some(order) = self.from.clone() else { return Ok(()) };
        self.open(Order { paused: self.paused, ..order })
    }
    /// Новости станции: поймали, сменилась песня, пропала. `false` — звука от неё ещё не было.
    fn news(&mut self) -> Result<bool> {
        // Ссылку спросили наперёд, а сервер ответил, когда её очередь уже настала, и там эфир или большой файл. Наперёд такое не качают — спрашиваем снова.
        if self.radio.as_ref().is_some_and(Radio::aired) {
            let cards = if self.barred { 0 } else { self.cards };
            if let Some(order) = self.from.clone() {
                self.fetch(&order, cards)?;
            }
            return Ok(false);
        }
        let Some(radio) = &self.radio else { return Ok(true) };
        let (tuned, words) = (radio.tuned(), radio.words());
        *self.shared.coming.lock() = radio.coming();
        let changed = words.is_some();
        if let Some(words) = words {
            self.words = words;
        }
        if let Some(caught) = tuned {
            let song = match caught? {
                Caught::Stream(song) => song,
                Caught::File(song, ours) => {
                    let Some(mut order) = self.from.take() else { return Ok(false) };
                    self.leave_radio();
                    self.keep(&mut order, song, ours);
                    self.from = Some(order);
                    if let Some(part) = self.begin()? {
                        self.go(part, false)?;
                    }
                    return Ok(self.song.is_some());
                }
            };
            let part = Part {
                id: self.from.as_ref().map_or(0, |from| from.id),
                about: Arc::new(self.signed(&song.about)),
                cover: self.words.cover.clone(),
                start: 0,
                base: 0,
            };
            (self.song, self.read, self.thirsty) = (Some(song), false, true);
            self.go(part, false)?;
        } else if let (true, Some(song)) = (changed, &self.song) {
            let about = Arc::new(self.signed(&song.about));
            let cover = &self.words.cover;
            self.shared.now.lock().parts.iter_mut().for_each(|part| (part.about, part.cover) = (about.clone(), cover.clone()));
        }
        Ok(self.song.is_some())
    }
    /// Что модуль узнал о звуке и что станция говорит о песне — вместе. У файла, который играет на ходу, подписи свои.
    fn signed(&self, about: &About) -> About {
        if !about.live {
            return about.clone();
        }
        let Words { station, title, artist, art, .. } = self.words.clone();
        About { title, artist, album: station, art, ..about.clone() }
    }
    /// Запас кончился — замолчать и копить, набрался — играть. Без этого после каждой заминки сети звук шёл бы клочками. `over` — всё
    /// отданное уже прозвучало.
    fn quench(&mut self, over: bool) -> Result {
        let Some(sink) = &mut self.sink else { return Ok(()) };
        let (ahead, given) = {
            let now = self.shared.now.lock();
            (now.given.saturating_sub(now.heard) * 1000 / u64::from(now.rate.max(1)), now.given)
        };
        // Файл дочитан или запас полон (у 96 кГц он меньше секунды) — ждать больше нечего, сколько бы ни набралось.
        let full = ahead > 0 && self.gone < self.piece.len();
        let phase = if self.thirsty && (ahead >= ENOUGH || full || self.read) {
            if self.paused { Phase::Paused } else { Phase::Playing }
        } else if !self.thirsty && over && given > 0 && !self.read {
            Phase::Opening
        } else {
            return Ok(());
        };
        self.thirsty = phase == Phase::Opening;
        sink.pause(self.thirsty || self.paused)?;
        let mut now = self.shared.now.lock();
        now.hold();
        now.phase = phase;
        Ok(())
    }
    /// Пауза закрывает станцию, а «играть» открывает её снова.
    fn pause_air(&mut self, paused: bool) -> Result {
        let phase = self.shared.now.lock().phase;
        match phase {
            Phase::Playing | Phase::Opening if paused => {
                let at = self.here().unwrap_or(0);
                self.leave_radio();
                self.song = None;
                self.close_sink();
                let mut now = self.shared.now.lock();
                now.phase = Phase::Paused;
                now.parts.iter_mut().for_each(|part| (part.start, part.base) = (0, at));
                Ok(())
            }
            Phase::Paused | Phase::Ended if !paused => self.tune(),
            _ => Ok(()),
        }
    }

    // ---- Файлы ----

    /// Открыть песню `self.from`: файл, место в нём, обложка. `None` — она по ссылке: в сеть пошёл отдельный поток, и песня заиграет, когда он
    /// позвонит ([`news`](Self::news)).
    fn begin(&mut self) -> Result<Option<Part>> {
        (self.song, self.read) = (None, false);
        let order = self.from.clone().ok_or(Error::NOT_FOUND)?;
        let cards = if self.barred { 0 } else { self.cards };
        let song = match self.fetched.take() {
            Some(song) => song,
            None if matches!(order.from, From::Net(_)) => return self.fetch(&order, cards).map(|()| None),
            None => Song::open_for(&order.from, order.song, cards)?,
        };
        let base = match () {
            () if !self.even && song.about.can_level => song.even(false, order.at)?,
            () if order.at > 0 && song.about.can_seek => song.seek(order.at)?,
            () => 0,
        };
        let cover = if song.about.picture > 0 { song.picture().ok().filter(|data| !data.is_empty()).map(Arc::new) } else { None };
        let part = Part { id: order.id, about: Arc::new(song.about.clone()), cover, start: 0, base };
        self.song = Some(song);
        Ok(Some(part))
    }
    /// Пойти за песней в сеть. Её уже качают наперёд — дождёмся того же потока.
    fn fetch(&mut self, order: &Order, cards: u32) -> Result {
        self.leave_radio();
        let Some(ahead) = self.wish(Some(order)) else { return Err(Error::NOT_FOUND) };
        let ours = self.ahead.take_if(|(wish, radio)| *wish == ahead && cards == ahead.cards && !radio.useless());
        self.radio = Some(match ours {
            Some((_, radio)) => radio,
            None => Radio::new(Wish { cards, ahead: false, ..ahead }, self.shared.bell.clone())?,
        });
        *self.shared.coming.lock() = Coming::Unknown;
        self.shared.now.lock().phase = Phase::Opening;
        Ok(())
    }
    fn fail(&mut self, why: Error) {
        self.leave_radio();
        self.leave_ahead();
        let (id, at) = self.from.as_ref().map_or((0, 0), |order| (order.id, order.at));
        self.close_sink();
        (self.song, self.before, self.next, self.later, self.read) = (None, None, None, None, false);
        let mut now = self.shared.now.lock();
        (now.phase, now.id, now.aim, now.place) = (Phase::Failed(why), id, None, at);
        now.parts.clear();
    }
    fn stop(&mut self) {
        self.leave_radio();
        self.leave_ahead();
        self.close_sink();
        (self.song, self.from, self.before, self.next, self.later, self.trouble, self.read) = (None, None, None, None, None, None, false);
        let mut now = self.shared.now.lock();
        (now.phase, now.aim, now.place) = (Phase::Nothing, None, 0);
        now.parts.clear();
    }
    fn pause(&mut self, paused: bool) -> Result {
        let phase = self.shared.now.lock().phase;
        self.paused = paused;
        if self.on_air() {
            return self.pause_air(paused);
        }
        match phase {
            Phase::Playing | Phase::Paused => {
                if !paused {
                    self.unplugged();
                }
                if let Some(sink) = &mut self.sink {
                    sink.pause(paused)?;
                }
                self.look()?;
                let mut now = self.shared.now.lock();
                now.hold();
                now.phase = if paused { Phase::Paused } else { Phase::Playing };
                Ok(())
            }
            Phase::Ended if !paused => self.jump(0), // доиграла, а человек нажал «играть»: с начала
            Phase::Opening => self.sink.as_mut().map_or(Ok(()), |sink| sink.pause(paused)),
            _ => Ok(()),
        }
    }
    /// Перематывают то, что слышно.
    fn seek(&mut self, ms: u32, number: u32) -> Result {
        let can = self.shared.now.lock().part().is_some_and(|part| part.about.can_seek);
        let done = if can { self.jump(ms) } else { Ok(()) };
        // Пока перематывали, могли попросить ещё раз: тогда время показывает уже следующее место.
        let mut now = self.shared.now.lock();
        now.aim = now.aim.filter(|(last, _)| *last != number);
        done
    }
    /// Играть слышимую песню с этой миллисекунды — или с начала, если перематывать её нельзя.
    fn jump(&mut self, ms: u32) -> Result {
        if self.on_air() {
            return self.tune();
        }
        let heard = self.shared.now.lock().part().cloned();
        let Some(part) = heard else { return Ok(()) };
        self.hush();
        self.shared.now.lock().parts.iter_mut().for_each(|part| part.base = ms);
        let ours = self.from.as_ref().is_some_and(|from| from.id == part.id);
        // Карта, которой нужен весь файл, пропала или не успела его получить — песню открываем заново: файл придёт только с её начала.
        let whole = self.sink.is_some() || !part.about.module();
        let (part, same) = match &self.song {
            Some(song) if ours && whole && part.about.can_seek => {
                let base = if part.about.can_level { song.even(self.even, ms)? } else { song.seek(ms)? };
                (Part { base, ..part }, true)
            }
            _ => {
                // Наперёд уже читали следующую: возвращаемся к нынешней, а та снова ждёт очереди.
                if !ours {
                    self.next = self.from.take();
                    self.from = self.before.take();
                }
                if let Some(from) = &mut self.from {
                    from.at = ms;
                }
                let Some(part) = self.begin()? else { return Ok(()) };
                (part, false)
            }
        };
        self.go(part, same)
    }
    /// На каком месте песня, которую слышно.
    fn here(&self) -> Option<u32> {
        let now = self.shared.now.lock();
        now.part().map(|part| now.at(part))
    }
    /// Нормализатор включили или выключили. Готовый звук ровняет служба `audio`, и слышно это сразу. А MIDI и музыку микросхем ровняет их модуль:
    /// всё, что прочитано у него наперёд, — с прежней громкостью. Поэтому возвращаемся к месту, которое слышно, и читаем с него заново. Наперёд
    /// могла быть прочитана и следующая песня — тогда ради неё.
    fn set_even(&mut self, on: bool) -> Result {
        if core::mem::replace(&mut self.even, on) == on {
            return Ok(());
        }
        if let Some(Sink::Sound(stream)) = &self.sink {
            stream.even(on);
        }
        let (phase, heard, can_seek) = {
            let now = self.shared.now.lock();
            let part = now.part();
            (now.phase, part.is_some_and(|part| part.about.can_level), part.is_some_and(|part| part.about.can_seek))
        };
        let ahead = can_seek && self.song.as_ref().is_some_and(|song| song.about.can_level);
        let Some(at) = self.here().filter(|_| (heard || ahead) && matches!(phase, Phase::Playing | Phase::Paused)) else { return Ok(()) };
        self.jump(at)
    }
    /// Карты разрешили или запретили: если нынешняя песня теперь должна звучать в другом месте, она переходит туда.
    fn set_cards(&mut self, cards: u32) -> Result {
        (self.cards, self.barred) = (cards, false);
        self.leave_ahead(); // скачанное наперёд открыто для прежних карт
        let (phase, moves) = {
            let now = self.shared.now.lock();
            (now.phase, now.part().is_some_and(|part| (part.about.sample == 0) != (part.about.cards & cards != 0)))
        };
        let heard = matches!(phase, Phase::Playing | Phase::Paused) || self.loading();
        let Some(at) = self.here().filter(|_| moves && heard) else { return Ok(()) };
        self.song = None; // открыта для прежнего места: записи и отсчёты — два разных чтения
        self.jump(at)
    }
    /// Служба звука или музыки перезапустилась, Evo сбросили: поток и песня в нём пропали. Открываем заново и продолжаем с того же места.
    fn again(&mut self, why: Error) -> Result<Duration> {
        let card = matches!(self.sink, Some(Sink::Card(_)));
        let here = {
            let now = self.shared.now.lock();
            now.part().map(|part| (part.id, now.at(part)))
        };
        // Не выйдет ничего — песня оборвётся здесь, и отсюда же её продолжит `retry`.
        if let (Some((id, at)), Some(from)) = (here, &mut self.from)
            && from.id == id
        {
            from.at = at;
        }
        let Some((_, at)) = here.filter(|_| card || matches!(why, Error::RESTARTED | Error::NOT_FOUND)) else { return Err(why) };
        // Карта пропала — песня доиграет звуком. Служба карт перезапустилась — карта ещё пригодится.
        self.barred |= card && why != Error::RESTARTED;
        (self.sink, self.song) = (None, None);
        self.jump(at)?;
        Ok(Duration::ZERO)
    }
    fn retry(&mut self, paused: bool) -> Result {
        if !matches!(self.shared.now.lock().phase, Phase::Failed(_)) {
            return Ok(());
        }
        self.paused |= paused;
        self.tune()
    }
    fn turn(&mut self, number: u32) -> Result {
        let (Some(song), Some(from)) = (&mut self.song, &mut self.from) else { return Ok(()) };
        song.turn(number)?;
        (from.song, from.at) = (Some(number), 0);
        let (id, about) = (from.id, Arc::new(song.about.clone()));
        let cover = self.shared.now.lock().parts.last().and_then(|part| part.cover.clone());
        self.hush();
        if self.sink.is_none() && about.module() {
            let part = self.begin()?; // файл нужен карте заново
            return part.map_or(Ok(()), |part| self.go(part, false));
        }
        self.go(Part { id, about, cover, start: 0, base: 0 }, true)
    }

    // ---- Круг игры ----

    /// Один шаг: прочитать, отдать, посмотреть. Ответ — через сколько сделать следующий.
    fn step(&mut self) -> Result<Duration> {
        if !self.news()? {
            return Ok(crate::FOREVER); // станция позвонит
        }
        let loading = self.loading();
        if self.shared.now.lock().phase != Phase::Playing && !loading {
            return Ok(crate::FOREVER);
        }
        if self.unplugged() {
            self.pause(true)?; // наушники выключились: на колонках продолжать не будем
            return Ok(Duration::ZERO);
        }
        let over = self.look()?;
        if self.radio.is_some() {
            self.quench(over)?;
        }
        self.look_ahead()?;
        if over && let Some(part) = self.later.take() {
            self.go(part, false)?;
        }
        if self.later.is_some() {
            return Ok(Self::REST);
        }
        if self.gone == self.piece.len() && !self.read {
            self.fill()?;
            if self.piece.is_empty() && !self.read {
                return Ok(Duration::ZERO); // эфир молчит: подождали его в `fill`
            }
        }
        let Some(sink) = &mut self.sink else { return Ok(crate::FOREVER) };
        let loading = sink.loading();
        if self.gone < self.piece.len() {
            self.gone += sink.write(&self.piece[self.gone..])?;
            let mut now = self.shared.now.lock();
            now.given = sink.given();
            if loading && !sink.loading() {
                now.hold();
                now.phase = if self.paused { Phase::Paused } else { Phase::Playing };
            }
            // Файл карта берёт, как успевает, и отдых здесь только задержал бы песню.
            return Ok(if self.gone < self.piece.len() && !loading { Self::REST } else { Duration::ZERO });
        }
        // Песня дочитана.
        if !sink.finish()? {
            return Ok(Self::REST);
        }
        // Есть следующая — она встаёт сразу за ней, и паузы между ними нет.
        if let Some(mut next) = self.next.take() {
            if matches!(next.from, From::Net(_)) && !self.take_ahead(&mut next) {
                // Песня ещё не скачана, а станции нужно время, чтобы ответить: сначала дослушаем эту.
                if self.look()? {
                    self.open(next)?;
                } else {
                    self.next = Some(next);
                }
                return Ok(Self::REST);
            }
            let id = next.id;
            self.leave_radio(); // эта песня могла играть на ходу: её байты уже все здесь
            self.before = self.from.replace(next);
            self.barred = false;
            match self.begin() {
                Err(why) => (self.trouble, self.read) = (Some((id, why)), true),
                Ok(None) => {}
                Ok(Some(part)) => {
                    self.trouble = None;
                    let same = self.sink.as_ref().is_some_and(|sink| sink.suits(&part.about));
                    if same { self.attach(part) } else { self.later = Some(part) }
                }
            }
            return Ok(Duration::ZERO);
        }
        if !self.look()? {
            return Ok(Self::REST);
        }
        let mut now = self.shared.now.lock();
        match self.trouble.take() {
            Some((id, why)) => {
                (now.phase, now.id, now.aim, now.place) = (Phase::Failed(why), id, None, 0);
                now.parts.clear();
            }
            // Прозвучало всё, что отдали: счёт по часам мог чуть отстать.
            None => (now.phase, now.heard) = (Phase::Ended, now.given),
        }
        drop(now);
        self.sink = None; // молчащий поток службе не нужен, а карты — другим программам
        Ok(crate::FOREVER)
    }
    /// Следующий кусок песни, а заодно — спектру и столбикам.
    fn fill(&mut self) -> Result {
        let Some(song) = &self.song else { return Ok(()) };
        self.piece.resize(16384, 0);
        self.gone = 0;
        let got = if self.radio.is_none() {
            song.read(&mut self.piece)?
        } else if let Some(got) = song.read_soon(&mut self.piece, MOMENT)? {
            got
        } else {
            self.piece.clear();
            return Ok(());
        };
        self.piece.truncate(got);
        self.read = got == 0;
        // Читаем всегда последнюю из песен, что ушли в поток: её миллисекунды — это такие-то места потока.
        let (given, frame, rate, from) = {
            let now = self.shared.now.lock();
            (now.given, now.frame(), u64::from(now.rate), now.parts.last().map_or((0, 0), |part| (part.start, part.base)))
        };
        let mut trace = self.shared.trace.lock();
        trace.pass(frame); // окно может быть свёрнуто: тогда записи некому забирать, а копиться им незачем
        if let (Some(Sink::Sound(_)), false) = (&self.sink, trace.sound.is_empty()) {
            let place = (given % trace.sound.len() as u64) as usize;
            let mono = song.about.sample & AUDIO_MONO != 0;
            match song.about.sample & 0xFF {
                AUDIO_S16 => keep(&self.piece, mono, &mut trace.sound, place, |two: [u8; 2]| i16::from_le_bytes(two).into()),
                AUDIO_S32 => keep(&self.piece, mono, &mut trace.sound, place, |four: [u8; 4]| i32::from_le_bytes(four) >> 16),
                _ => keep(&self.piece, mono, &mut trace.sound, place, |four: [u8; 4]| (f32::from_le_bytes(four).clamp(-1.0, 1.0) * 32767.0) as i32),
            }
        }
        if song.about.voices > 0 {
            trace.levels.extend(song.levels()?.into_iter().map(|levels| (from.0 + u64::from(levels.at.saturating_sub(from.1)) * rate / 1000, levels)));
        }
        Ok(())
    }
}

/// Звук одним каналом — в круг `to` с места `place`. `sample` делает из байтов отсчёт от −32768 до 32767. Сюда приходит каждый отсчёт
/// песни, поэтому вид отсчётов выбирают один раз на кусок, а место в круге не считают делением.
fn keep<const N: usize>(sound: &[u8], mono: bool, to: &mut [i16], mut place: usize, sample: impl Fn([u8; N]) -> i32) {
    let mut put = |value: i32| {
        to[place] = value as i16;
        place = if place + 1 == to.len() { 0 } else { place + 1 };
    };
    let samples = sound.as_chunks::<N>().0;
    if mono {
        samples.iter().for_each(|&one| put(sample(one)));
    } else {
        samples.as_chunks::<2>().0.iter().for_each(|&[left, right]| put((sample(left) + sample(right)) / 2));
    }
}
