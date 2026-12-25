//! Поток-загрузчик: всё, для чего нужно прочитать приложение с диска или список разрешений.
use crate::{
    Crowd,
    app::{self, About, App},
    bytes,
    cache::Cache,
    consent::Consents,
    put, running,
};
use core::{
    sync::atomic::{AtomicU32, Ordering::SeqCst},
    time::Duration,
};
use os::{Error, FOREVER, Mutex, Request, Result, abi::*, alloc::string::String, alloc::vec::Vec, files::Files};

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
    last: Option<App>,
}

pub fn work(files: &'static Files, orders: &Queue, cache: &'static Cache) {
    let mut loader = Loader { files, cache, consents: Consents::load(files), last: None };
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
            PROGRAMS_ALLOW => finish(request, self.allow(data)),
            PROGRAMS_START => match self.start(data) {
                Ok(number) => request.reply(0, [number, 0, 0, 0], &[]),
                Err(why) => refuse(request, &why),
            },
            PROGRAMS_FORGET => finish(request, self.consents.forget(self.files, data).map_err(Refusal::from)),
            PROGRAMS_CLEAN => request.reply(0, [self.cache.clean(), 0, 0, 0], &[]),
            _ => match self.consents.at(request.arg()[0] as usize) {
                Some(known) => {
                    let mut view = programs_consent { mark: known.mark, ..Default::default() };
                    put(&mut view.name, &known.name);
                    put(&mut view.rights, &known.rights);
                    request.reply(0, [0; 4], bytes(&view))
                }
                None => request.refuse(Error::NOT_FOUND),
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
        self.last = Some(App::load(self.files, self.cache, bundle)?);
        Ok(())
    }

    fn look(&mut self, path: &[u8]) -> Done<programs_about> {
        self.load(path)?;
        let app = self.app()?;
        Ok(programs_about {
            mark: app.mark,
            answer: if app.about.never().is_some() {
                PROGRAMS_NEVER
            } else if self.consents.allowed(&app.mark, &app.about) {
                0
            } else {
                PROGRAMS_ASKS
            },
            ..view(&app.about, app.image.len() as u32)
        })
    }
    fn glance(&mut self, path: &[u8]) -> Done<programs_about> {
        let path = core::str::from_utf8(path).map_err(|_| Error::BAD_VALUE)?;
        let (about, size) = app::glance(self.files, &app::find(self.files, path)?)?;
        Ok(view(&about, size))
    }

    fn allow(&mut self, data: &[u8]) -> Done {
        let (mark, path) = data.split_at_checked(32).ok_or(Error::BAD_VALUE)?;
        self.load(path)?;
        let app = self.last.as_ref().ok_or(Error::IO)?;
        if app.mark != mark {
            return Err(Error::CHANGED.into());
        }
        possible(app)?;
        Ok(self.consents.allow(self.files, app.mark, &app.about)?)
    }

    fn start(&mut self, data: &[u8]) -> Done<u32> {
        let end = data.iter().position(|&byte| byte == 0).unwrap_or(data.len());
        let arguments = data.get(end + 1..).unwrap_or(&[]);
        if arguments.len() > 4096 {
            return Err(Error::TOO_BIG.into());
        }
        self.load(&data[..end])?;
        let app = self.app()?;
        possible(app)?;
        if !self.consents.allowed(&app.mark, &app.about) {
            return Err(Refusal(Error::DENIED, PROGRAMS_ASKS, String::new()));
        }
        let app = self.last.take().ok_or(Error::IO)?;
        let (bundle, mark, cached) = (app.bundle.clone(), app.mark, app.copy.is_some());
        let number = running::start(app, arguments).map_err(|(why, word)| Refusal(why, 0, word))?;
        os::info!("{bundle} started, number {number}");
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
fn possible(app: &App) -> Done {
    match app.about.never() {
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
