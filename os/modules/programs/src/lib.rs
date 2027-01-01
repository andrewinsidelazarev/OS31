//! Служба programs: приложения с дисков (`abi/programs.h`).
//!
//! ПОТОКИ. Главный отвечает на быстрые вопросы. Всё, что читает диск, — у потока-загрузчика (`loader`): он один, и просьбы стоят к
//! нему в очереди. Третий поток ждёт, какое приложение кончится. Четвёртый, самый неспешный, делает копии для системного кэша (`cache`).
//!
//! СБОЙ. Упадёт служба — приложения работают дальше: ядро запустит её заново, и она спросит у него, что сейчас работает. Место приложения
//! ядро хранит вместе с ним.
#![no_std]

mod app;
mod archive;
mod book;
mod cache;
mod check;
#[path = "../../../formats/common/codes.rs"]
mod codes;
mod consent;
#[path = "../../common/hex.rs"]
mod hex;
#[path = "../../../formats/common/inflate.rs"]
mod inflate;
mod loader;
mod origin;
mod running;
#[path = "../../common/sha256.rs"]
#[allow(dead_code)] // нарезка на блоки нужна другим хешам службы smb
mod sha256;

use os::{
    Error, FOREVER, Message, Port, Request, Result,
    abi::*,
    alloc::{boxed::Box, vec::Vec},
    files::Files,
    thread,
};

os::program!(main);

/// Структура ответа как байты.
pub fn bytes<T: Copy>(value: &T) -> &[u8] {
    // Все структуры programs.h состоят из байтов и 32-битных слов без промежутков между ними.
    unsafe { core::slice::from_raw_parts(core::ptr::from_ref(value).cast(), size_of::<T>()) }
}
/// Записать имя в поле структуры: лишнее отрезается, нуль в конце остаётся.
pub fn put(to: &mut [u8], text: &str) {
    let end = text.floor_char_boundary(to.len() - 1);
    to[..end].copy_from_slice(&text.as_bytes()[..end]);
}

/// Просьбы, которые нельзя выполнить сразу. Клиент мог бросить свою, не дождавшись; ядро её уже не считает, поэтому предел держим сами.
pub struct Crowd;
impl Crowd {
    pub const ALL: usize = 64;
    pub const ONE: usize = 8;

    /// Есть ли место ещё для одной просьбы этого процесса. Заодно выбрасывает брошенные.
    pub fn room<T>(list: &mut Vec<T>, process: u32, request: impl Fn(&T) -> &Request) -> bool {
        if list.len() * 2 >= Crowd::ALL || list.iter().filter(|other| request(other).process() == process).count() >= Crowd::ONE {
            list.retain(|other| !request(other).given_up());
        }
        list.len() < Crowd::ALL && list.iter().filter(|other| request(other).process() == process).count() < Crowd::ONE
    }
}

fn main() -> Result {
    let files: &'static Files = Box::leak(Box::new(Files::open()?));
    running::adopt();
    let port = Port::serve("programs")?;
    let orders: &'static loader::Queue = Box::leak(Box::new(loader::Queue::new()));
    let cache: &'static cache::Cache = Box::leak(Box::new(cache::Cache::new(files)));
    check::CHECKS.start(check::serve)?;
    let threads = [
        thread::spawn(32 * 1024, 4, move || loader::work(files, orders, cache))?,
        thread::spawn(12 * 1024, 5, running::watch)?,
        thread::spawn(24 * 1024, 2, move || cache.work())?,
    ];
    let mut buffer = os::alloc::vec![0; PROGRAMS_PATH_SIZE as usize + 4096 + 64];
    while !threads.iter().any(thread::Thread::finished) {
        match port.receive(&mut buffer, FOREVER)? {
            Message::Request(request, data) => {
                let whole = request.in_size() == data.len();
                if let Err(why) = serve(request, data, whole, orders) {
                    os::warn!("an answer was not sent: {why}");
                }
            }
            Message::Gone(client) => {
                running::forget_client(client);
                orders.forget_client(client);
            }
            Message::Event(_) => {}
        }
    }
    Err(Error::STOPPED)
}

fn serve(request: Request, data: &[u8], whole: bool, orders: &loader::Queue) -> Result {
    let (code, number) = (request.code(), request.arg()[0]);
    // Проверка ходит в сеть по адресу из самой программы. Право на неё есть только у оболочки и консоли: иначе программа, которой сеть закрыли, посылала бы
    // так вести куда угодно.
    let right = if matches!(code, PROGRAMS_ALLOW | PROGRAMS_FORGET | PROGRAMS_CHECK) { "programs.allow" } else { "programs" };
    if !request.has_right(right) {
        return request.refuse(Error::DENIED); // ret0 — PROGRAMS_NO_RIGHT, то есть нуль
    }
    if !whole {
        return request.refuse(Error::TOO_BIG);
    }
    let done = match code {
        PROGRAMS_LOOK | PROGRAMS_ABOUT | PROGRAMS_ALLOW | PROGRAMS_START | PROGRAMS_ALLOWED | PROGRAMS_FORGET | PROGRAMS_CLEAN | PROGRAMS_CACHE
        | PROGRAMS_HOME | PROGRAMS_PASSPORT | PROGRAMS_ORIGIN | PROGRAMS_CHECK => orders.push(request, data),
        PROGRAMS_LIST => running::next(request, number),
        PROGRAMS_WAIT => running::wait(request, number, false),
        PROGRAMS_STOP => running::wait(request, number, true),
        _ => request.refuse(Error::NO_OPERATION),
    };
    // Клиент не дождался и ушёл — это его дело, а не ошибка службы.
    if done == Err(Error::BAD_HANDLE) { Ok(()) } else { done }
}
