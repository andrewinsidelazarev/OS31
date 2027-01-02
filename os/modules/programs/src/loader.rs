//! Поток-загрузчик: всё, для чего нужно прочитать приложение с диска или список разрешений.
use crate::{
    Crowd,
    app::{self, About, App, OWN_APPS},
    bytes,
    cache::Cache,
    check::{self, CHECKS},
    consent::Consents,
    origin::{Origin, Origins, field},
    put, running,
};
use core::{
    sync::atomic::{AtomicU32, Ordering::SeqCst},
    time::Duration,
};
use os::{
    Error, FOREVER, Mutex, Request, Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    files::Files,
};

/// Прочитанную программу держим ещё минуту: пользователь смотрит, что ей разрешить, а потом она запускается.
const KEEP: Duration = Duration::from_secs(60);

struct Order {
    request: Request,
    data: Vec<u8>,
}
pub struct Queue {
    list: Mutex<Vec<Order>>,
    count: AtomicU32,
}
impl Queue {
    pub fn new() -> Queue {
        Queue { list: Mutex::new(Vec::new()), count: AtomicU32::new(0) }
    }
    pub fn push(&self, request: Request, data: &[u8]) -> Result {
        let mut list = self.list.lock();
        if !Crowd::room(&mut list, request.process(), |order| &order.request) {
            return request.refuse(Error::FULL);
        }
        list.push(Order { request, data: data.into() });
        drop(list);
        self.count.fetch_add(1, SeqCst);
        os::wake(&self.count, 1).map(drop)
    }
    fn take(&self, time: Duration) -> Option<Order> {
        loop {
            let seen = self.count.load(SeqCst);
            {
                let mut list = self.list.lock();
                if !list.is_empty() {
                    return Some(list.remove(0));
                }
            }
            if os::wait(&self.count, seen, time) == Err(Error::TIMEOUT) {
                return None;
            }
        }
    }
    pub fn forget_client(&self, client: u32) {
        self.list.lock().retain(|order| order.request.client() != client);
    }
}

/// Отказ: ошибка, ret0 и слово к ней.
struct Refusal(Error, u32, String);
impl From<Error> for Refusal {
    fn from(why: Error) -> Refusal {
        Refusal(why, 0, String::new())
    }
}
type Done<T = ()> = core::result::Result<T, Refusal>;

struct Loader {
    files: &'static Files,
    cache: &'static Cache,
    consents: Consents,
    origins: Origins,
    last: Option<App>,
}

pub fn work(files: &'static Files, orders: &Queue, cache: &'static Cache) {
    let mut loader = Loader { files, cache, consents: Consents::new(), origins: Origins::new(), last: None };
    loop {
        let Some(order) = orders.take(if loader.last.is_some() { KEEP } else { FOREVER }) else {
            loader.last = None;
            continue;
        };
        if order.request.given_up() {
            continue; // не дождался и ушёл: незачем и читать
        }
        cache.busy(true);
        loader.serve(order.request, &order.data);
        cache.busy(false);
    }
}

impl Loader {
    fn serve(&mut self, request: Request, data: &[u8]) {
        let _ = match request.code() {
            PROGRAMS_LOOK => match self.look(data) {
                Ok(view) => request.reply(0, [0; 4], bytes(&view)),
                Err(why) => refuse(request, &why),
            },
            PROGRAMS_ABOUT => match self.glance(data) {
                Ok(view) => request.reply(0, [0; 4], bytes(&view)),
                Err(why) => refuse(request, &why),
            },
            PROGRAMS_PASSPORT => match self.passport(data) {
                Ok(text) if text.len() > request.out_size() => request.refuse(Error::TOO_BIG),
                Ok(text) => request.reply(0, [0; 4], text.as_bytes()),
                Err(why) => refuse(request, &why),
            },
            PROGRAMS_ORIGIN => match self.name(data).and_then(|(_, papers)| Ok(self.origins.of(self.files, field(&papers, "name"))?)) {
                Ok(Some(known)) => request.reply(0, [0; 4], known.text().as_bytes()),
                Ok(None) => request.refuse(Error::NOT_FOUND),
                Err(why) => refuse(request, &why),
            },
            // Сеть может думать минуты: у проверки свой поток, а этот нужен другим.
            PROGRAMS_CHECK => match self.name(data).and_then(|(bundle, papers)| Ok((bundle, self.origins.link(self.files, &papers)?))) {
                Ok((bundle, (link, known))) => {
                    CHECKS.take();
                    CHECKS.give(check::Job { request, files: self.files, bundle, link, known });
                    Ok(())
                }
                Err(Refusal(why, _, word)) => refuse(request, &Refusal(why, check::HERE, word)),
            },
            PROGRAMS_ALLOW => finish(request, self.allow(data)),
            PROGRAMS_START => match self.start(data) {
                Ok(number) => request.reply(0, [number, 0, 0, 0], &[]),
                Err(why) => refuse(request, &why),
            },
            PROGRAMS_FORGET => finish(request, self.consents.forget(self.files, data).map_err(Refusal::from)),
            PROGRAMS_CLEAN => request.reply(0, [self.cache.clean(), 0, 0, 0], &[]),
            PROGRAMS_CACHE => match self.cache.show(request.arg()[0] as usize) {
                Some((path, about)) => request.reply(0, about, path.as_bytes()),
                None => request.refuse(Error::NOT_FOUND),
            },
            PROGRAMS_HOME => {
                let name = core::str::from_utf8(data).map_err(|_| Error::BAD_VALUE);
                let done = name.and_then(|name| self.cache.choose(name, request.arg()[0] == 1));
                finish(request, done.map_err(Refusal::from))
            }
            _ => match self.consents.at(self.files, request.arg()[0] as usize) {
                Ok(known) => {
                    let mut view = programs_consent { mark: known.mark, ..Default::default() };
                    put(&mut view.name, &known.name);
                    put(&mut view.rights, &known.rights);
                    request.reply(0, [0; 4], bytes(&view))
                }
                Err(why) => request.refuse(why),
            },
        };
    }

    /// Прочитать приложение в `self.last`. Только что прочитанное второй раз не читаем.
    fn load(&mut self, path: &[u8]) -> Result {
        let path = core::str::from_utf8(path).map_err(|_| Error::BAD_VALUE)?;
        let mut done = self.try_load(path);
        if done == Err(Error::RESTARTED) {
            done = self.try_load(path); // служба files упала и поднялась: открытых файлов у нас ещё не было
        }
        done
    }
    fn app(&self) -> Result<&App> {
        self.last.as_ref().ok_or(Error::IO)
    }
    fn try_load(&mut self, path: &str) -> Result {
        let bundle = app::find(self.files, path)?;
        if self.last.as_ref().is_some_and(|last| last.is_fresh(self.files, &bundle)) {
            return Ok(());
        }
        self.last = None; // сперва отдать прежнюю: двум большим программам места может не хватить
        let app = App::load(self.files, self.cache, bundle)?;
        self.free_name(&app)?;
        self.last = Some(app);
        Ok(())
    }

    fn look(&mut self, path: &[u8]) -> Done<programs_about> {
        self.load(path)?;
        let app = self.app()?;
        let never = app.about.never(own(&app.bundle)).is_some();
        let answer = if never { PROGRAMS_NEVER } else { self.question()? };
        let app = self.app()?;
        Ok(programs_about { mark: app.mark, answer, ..view(&app.about, app.image.len() as u32) })
    }
    /// О чём надо спросить человека, прежде чем запускать прочитанное; 0 — не о чем. Программы самой ОС принесло её обновление, и о них не спрашивают.
    fn question(&mut self) -> Result<u32> {
        let app = self.last.as_ref().ok_or(Error::IO)?;
        if own(&app.bundle) {
            return Ok(0);
        }
        Ok(match self.origins.doubt(self.files, app)? {
            0 if self.consents.allowed(self.files, &app.mark, &app.about)? => 0,
            0 => PROGRAMS_ASKS,
            doubt => doubt,
        })
    }
    /// По имени программы служба настроек отдаёт ей её настройки, а «Пуск» — файлы, которые ей открывают. Поэтому именем приложения самой ОС чужая программа
    /// назваться не может. Имена её модулей бережёт ядро.
    fn free_name(&self, app: &App) -> Result {
        let ours = |name: &str| app::glance(self.files, &format!("{OWN_APPS}{name}")).is_ok_and(|(about, _)| about.name == app.about.name);
        let folder = OWN_APPS.trim_end_matches('/');
        let taken = !own(&app.bundle) && self.files.list(folder).unwrap_or_default().iter().any(|(name, info)| info.folder && ours(name));
        if taken { Err(Error::EXISTS) } else { Ok(()) }
    }
    fn name(&mut self, path: &[u8]) -> Done<(String, String)> {
        let path = core::str::from_utf8(path).map_err(|_| Error::BAD_VALUE)?;
        let bundle = app::find(self.files, path)?;
        let papers = app::papers(self.files, &bundle)?;
        Ok((bundle, papers))
    }
    fn glance(&mut self, path: &[u8]) -> Done<programs_about> {
        let path = core::str::from_utf8(path).map_err(|_| Error::BAD_VALUE)?;
        let (about, size) = app::glance(self.files, &app::find(self.files, path)?)?;
        Ok(view(&about, size))
    }
    fn passport(&mut self, path: &[u8]) -> Done<String> {
        let (_, papers) = self.name(path)?;
        // Есть ли с чем сверить, говорим мы, а не программа: свою строку `check` она могла бы и придумать.
        let mut text: String = papers.lines().filter(|line| !line.starts_with("check ")).flat_map(|line| [line, "\n"]).collect();
        if let Some(host) = self.origins.link(self.files, &papers).ok().and_then(|(link, _)| check::host(&link)) {
            text += &format!("check {host}\n");
        }
        Ok(text)
    }

    fn allow(&mut self, data: &[u8]) -> Done {
        let (mark, path) = data.split_at_checked(32).ok_or(Error::BAD_VALUE)?;
        self.load(path)?;
        let app = self.last.as_ref().ok_or(Error::IO)?;
        if app.mark != mark {
            return Err(Error::CHANGED.into());
        }
        possible(app)?;
        // Ответ человека — один, а записей две. Вторая не удалась — убираем и первую: отказ значит «ничего не изменилось».
        let before = self.consents.allowed(self.files, &app.mark, &app.about)?;
        self.consents.allow(self.files, app.mark, &app.about)?;
        let done = self.origins.remember(self.files, Origin::of(app));
        if done.is_err() && !before {
            let _ = self.consents.forget(self.files, &app.mark);
        }
        Ok(done?)
    }

    fn start(&mut self, data: &[u8]) -> Done<u32> {
        let end = data.iter().position(|&byte| byte == 0).unwrap_or(data.len());
        let arguments = data.get(end + 1..).unwrap_or(&[]);
        if arguments.len() > 4096 {
            return Err(Error::TOO_BIG.into());
        }
        self.load(&data[..end])?;
        possible(self.app()?)?;
        let question = self.question()?;
        if question != 0 {
            return Err(Refusal(Error::DENIED, question, String::new()));
        }
        let app = self.last.take().ok_or(Error::IO)?;
        let (bundle, mark, cached, origin) = (app.bundle.clone(), app.mark, app.copy.is_some(), Origin::of(&app));
        let place = app.place(self.files)?;
        let number = running::start(app, arguments, &place).map_err(|(why, number, word)| Refusal(why, number, word))?;
        os::info!("{bundle} started, number {number}");
        // Помним ту, что запустилась. Не записалось — не повод её снимать: в следующий раз ОС сравнит с прежней записью.
        let name = origin.name.clone();
        if let Err(why) = self.origins.remember(self.files, origin) {
            os::warn!("cannot remember where {name} comes from: {why}");
        }
        if !cached {
            self.cache.wish(bundle, mark);
        }
        Ok(number)
    }
}

/// Описание для клиента: всё, кроме метки и ответа.
fn view(about: &About, size: u32) -> programs_about {
    let mut view = programs_about { version: about.version, size, memory: about.memory, ..Default::default() };
    put(&mut view.name, &about.name);
    put(&mut view.rights, &about.rights());
    put(&mut view.about, &about.text);
    put(&mut view.theme, about.theme);
    view
}
/// Приложение самой ОС: лежит на её диске в папке SYSTEM31/APPS. Туда пишет только обновление ОС (нужно право system.write),
/// поэтому о правах таких приложений человека не спрашивают — как не спрашивают о правах модулей ОС. Путь здесь настоящий,
/// ссылки уже пройдены: ссылка из этой папки на чужую программу доверия не даёт.
fn own(bundle: &str) -> bool {
    bundle.starts_with(OWN_APPS)
}
fn possible(app: &App) -> Done {
    match app.about.never(own(&app.bundle)) {
        Some(right) => Err(Refusal(Error::DENIED, PROGRAMS_NEVER, right.into())),
        None => Ok(()),
    }
}
fn finish(request: Request, done: Done) -> Result {
    match done {
        Ok(()) => request.reply(0, [0; 4], &[]),
        Err(why) => refuse(request, &why),
    }
}
fn refuse(request: Request, why: &Refusal) -> Result {
    let mut word = [0; 32];
    put(&mut word, &why.2);
    let room = request.out_size().min(word.len());
    let word = if why.2.is_empty() { &[] } else { &word[..room] };
    request.refuse_with(why.0, [why.1, 0, 0, 0], word)
}
