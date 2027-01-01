//! Обмен между модулями: клиент вызывает службу, служба отвечает.
use crate::{Plain, abi, bytes_of_mut, system::*};
use alloc::vec::Vec;
use core::{marker::PhantomData, ptr, time::Duration};

/// Ручка ядра. Закрывается сама.
pub(crate) struct Handle(i32);
impl Handle {
    pub(crate) unsafe fn ask(number: u32, a: [usize; 5]) -> Result<Handle> {
        unsafe { ask(number, a) }.map(|handle| Handle(handle as i32))
    }
    pub(crate) fn number(&self) -> usize {
        self.0 as usize
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { system(abi::OS_SYS_CLOSE, [self.number(), 0, 0, 0, 0]) };
    }
}

// ---- Клиент ----

/// Связь со службой или драйвером. Имя должно быть в описании модуля: `needs` или `wants`.
pub struct Service(Handle);
impl Service {
    pub fn open(interface: &str) -> Result<Service> {
        unsafe { Handle::ask(abi::OS_SYS_OPEN, [interface.as_ptr() as usize, interface.len(), 0, 0, 0]) }.map(Service)
    }
    /// Вызвать службу и дождаться ответа. Отказ службы — `Err`.
    pub fn call(&self, mut call: Call) -> Result<Answer> {
        let status = unsafe { ask(abi::OS_SYS_CALL, [self.0.number(), ptr::from_mut(&mut call.0) as usize, 0, 0, 0]) }?;
        Ok(Answer { status, ret: call.0.ret, size: call.0.out_done as usize })
    }
    /// Вызов, на который служба отвечает структурой из `abi`. Ответила короче — остальное нули.
    pub fn read<T: Plain + Default>(&self, call: Call) -> Result<T> {
        let mut answer = [T::default()];
        self.call(call.receive(bytes_of_mut(&mut answer))).map(|_| answer[0])
    }
    /// Всё, что служба перечисляет по номеру: первое число вызова — с нуля, пока не ответит `NOT_FOUND`.
    pub fn all<T: Plain + Default>(&self, code: u32) -> Result<Vec<T>> {
        let mut found = Vec::new();
        loop {
            match self.read(Call::new(code).args([found.len() as u32, 0, 0, 0])) {
                Ok(one) => found.push(one),
                Err(Error::NOT_FOUND) => return Ok(found),
                Err(why) => return Err(why),
            }
        }
    }
    /// Подписаться: операция `code`, данные `what`, события — в `port`. Служба перезапустилась — в порт придёт `Message::Gone`, и
    /// подписаться надо заново. Первый вызов после этого она встречает отказом `RESTARTED`: «я вас не помню». Подписке он не помеха —
    /// она как раз и знакомит нас снова, поэтому просим ещё раз.
    pub fn watch(&self, code: u32, what: &[u8], port: &Port) -> Result {
        loop {
            match self.call(Call::new(code).send(what).events_to(port)) {
                Err(Error::RESTARTED) => {}
                done => return done.map(drop),
            }
        }
    }
    /// То же, что `call`, но и с отказом приходит то, что служба к нему приложила: числа и данные.
    pub fn attempt(&self, mut call: Call) -> (Result<u32>, Answer) {
        let status = unsafe { ask(abi::OS_SYS_CALL, [self.0.number(), ptr::from_mut(&mut call.0) as usize, 0, 0, 0]) };
        (status, Answer { status: status.unwrap_or(0), ret: call.0.ret, size: call.0.out_done as usize })
    }
}

/// Что ответила служба: её число, ещё четыре числа и сколько байтов легло в буфер.
#[derive(Clone, Copy, Debug)]
pub struct Answer {
    pub status: u32,
    pub ret: [u32; 4],
    pub size: usize,
}

/// Вызов: код операции и всё, что к нему приложено.
///
/// ```ignore
/// let answer = service.call(Call::new(FILES_READ).args([number, 0, 0, 0]).receive(&mut buffer))?;
/// ```
pub struct Call<'a>(abi::os_call, PhantomData<&'a mut [u8]>);
impl<'a> Call<'a> {
    pub fn new(code: u32) -> Self {
        Call(abi::os_call { code, timeout_ms: abi::OS_FOREVER, ..Default::default() }, PhantomData)
    }
    pub fn args(mut self, arg: [u32; 4]) -> Self {
        self.0.arg = arg;
        self
    }
    /// Данные службе.
    pub fn send(mut self, data: &'a [u8]) -> Self {
        (self.0.r#in, self.0.in_size) = (data.as_ptr().cast(), data.len() as u32);
        self
    }
    /// Место под ответ.
    pub fn receive(mut self, buffer: &'a mut [u8]) -> Self {
        (self.0.out, self.0.out_size) = (buffer.as_mut_ptr().cast(), buffer.len() as u32);
        self
    }
    /// Свой порт, куда служба сможет слать события.
    pub fn events_to(mut self, port: &'a Port) -> Self {
        self.0.pass = port.0.number() as i32;
        self
    }
    /// Сколько ждать ответа. Не указано — сколько понадобится.
    pub fn timeout(mut self, time: Duration) -> Self {
        self.0.timeout_ms = milliseconds(time) as u32;
        self
    }
}

// ---- Служба ----

/// Порт: сюда приходят вызовы и события.
pub struct Port(Handle);
/// Номер порта — чтобы узнать, куда пришло, если портов несколько.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PortId(i32);

impl Port {
    /// Порт для событий.
    pub fn new() -> Result<Port> {
        unsafe { Handle::ask(abi::OS_SYS_PORT, [0; 5]) }.map(Port)
    }
    /// «Служба готова»: порт интерфейса, названного в описании строкой `provides`.
    pub fn serve(interface: &str) -> Result<Port> {
        unsafe { Handle::ask(abi::OS_SYS_SERVE, [interface.as_ptr() as usize, interface.len(), 0, 0, 0]) }.map(Port)
    }
    pub fn id(&self) -> PortId {
        PortId(self.0.0)
    }
    /// «Лишнее отдам, когда попросят». Обычно одна программа обязана оставить другим до трёх с половиной мегабайтов; давшая обещание может
    /// занять и их. Когда памяти не хватит кому-то ещё, сюда придёт событие `code`, а в `arg[0]` — сколько байтов нужно: тогда сразу
    /// выбрасываем всё, что можно сделать или прочитать заново. Тот, кому не хватило, ждёт полторы секунды.
    pub fn lend(&self, code: u32) -> Result {
        unsafe { ask(abi::OS_SYS_LEND, [self.0.number(), code as usize, 0, 0, 0]) }.map(|_| ())
    }
    /// Дождаться вызова или события. Данные вызова ложатся в `buffer`; что не поместилось — [`Request::fetch`].
    pub fn receive<'a>(&self, buffer: &'a mut [u8], time: Duration) -> Result<Message<'a>> {
        receive(self.0.number(), buffer, time).map(|(_, message)| message)
    }
}
/// То же, но со всех своих портов сразу.
pub fn receive_any(buffer: &mut [u8], time: Duration) -> Result<(PortId, Message<'_>)> {
    receive(0, buffer, time)
}

fn receive(port: usize, buffer: &mut [u8], time: Duration) -> Result<(PortId, Message<'_>)> {
    let mut r = abi::os_request::default();
    unsafe { ask(abi::OS_SYS_RECEIVE, [port, ptr::from_mut(&mut r) as usize, buffer.as_mut_ptr() as usize, buffer.len(), milliseconds(time)]) }?;
    let from = PortId(r.port);
    let message = if r.code == abi::OS_CODE_DISCONNECT && r.token == 0 {
        Message::Gone(r.client)
    } else if r.token == 0 {
        Message::Event(Event { code: r.code, arg: r.arg })
    } else {
        let sender = (r.passed > 0).then(|| Sender(Handle(r.passed)));
        let data = &buffer[..buffer.len().min(r.in_size as usize)];
        Message::Request(Request { raw: r, sender }, data)
    };
    Ok((from, message))
}

/// Что пришло в порт.
pub enum Message<'a> {
    /// Вызов и начало его данных.
    Request(Request, &'a [u8]),
    Event(Event),
    /// Клиента с этим номером больше нет: забыть всё, что о нём помнили.
    Gone(u32),
}

/// Событие: ответа на него не ждут.
#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub code: u32,
    pub arg: [u32; 4],
}

/// Вызов, на который надо ответить. Ответить можно и позже: клиент ждёт. Если вызов бросить без ответа,
/// клиент получит `NO_OPERATION` — «такой операции нет».
pub struct Request {
    raw: abi::os_request,
    sender: Option<Sender>,
}
impl Request {
    pub fn code(&self) -> u32 {
        self.raw.code
    }
    pub fn arg(&self) -> [u32; 4] {
        self.raw.arg
    }
    /// Номер процесса клиента.
    pub fn process(&self) -> u32 {
        self.raw.process
    }
    /// Номер связи: у одного клиента он постоянный.
    pub fn client(&self) -> u32 {
        self.raw.client
    }
    /// Имя модуля клиента.
    pub fn from(&self) -> &str {
        word(&self.raw.from)
    }
    /// Вид модуля клиента: `OS_KIND_...`.
    pub fn kind(&self) -> u32 {
        self.raw.kind
    }
    /// Сколько всего данных прислал клиент.
    pub fn in_size(&self) -> usize {
        self.raw.in_size as usize
    }
    /// Сколько байтов он готов принять.
    pub fn out_size(&self) -> usize {
        self.raw.out_size as usize
    }
    /// Есть ли в описании клиента это право.
    pub fn has_right(&self, right: &str) -> bool {
        let answer = unsafe { ask(abi::OS_SYS_RIGHT, [self.token(), right.as_ptr() as usize, right.len(), 0, 0]) };
        answer == Ok(1)
    }
    /// Программа с диска: привезла её не сама ОС. Место есть у каждого приложения (`abi/programs.h`), и у приложений ОС оно на её диске.
    pub fn is_stranger(&self) -> bool {
        let mut start = [0u8; 5];
        let size = unsafe { ask(abi::OS_SYS_PLACE, [self.token(), start.as_mut_ptr() as usize, start.len(), 0, 0]) };
        size.is_ok_and(|size| size > 0) && start != *b"/sys/"
    }
    /// Порт, который клиент дал для событий.
    pub fn take_sender(&mut self) -> Option<Sender> {
        self.sender.take()
    }
    /// Прочитать данные клиента со смещения `offset`. Возвращает, сколько прочитано; 0 — данные кончились.
    pub fn fetch(&self, offset: usize, to: &mut [u8]) -> Result<usize> {
        unsafe { ask(abi::OS_SYS_FETCH, [self.token(), offset, to.as_mut_ptr() as usize, to.len(), 0]) }.map(|n| n as usize)
    }
    /// Записать часть ответа. Возвращает, сколько поместилось у клиента.
    pub fn store(&self, offset: usize, from: &[u8]) -> Result<usize> {
        unsafe { ask(abi::OS_SYS_STORE, [self.token(), offset, from.as_ptr() as usize, from.len(), 0]) }.map(|n| n as usize)
    }
    /// Клиент не дождался и ушёл: отвечать уже некому.
    pub fn given_up(&self) -> bool {
        self.fetch(0, &mut []) == Err(Error::BAD_HANDLE)
    }
    /// Ответить: число (0 или больше), ещё четыре числа и данные.
    pub fn reply(self, status: u32, ret: [u32; 4], data: &[u8]) -> Result {
        self.finish(status as i32, &ret, data)
    }
    /// Отказать.
    pub fn refuse(self, why: Error) -> Result {
        self.finish(why.code(), &[0; 4], &[])
    }
    /// Отказать и объяснить: числа и данные клиент получит вместе с ошибкой.
    pub fn refuse_with(self, why: Error, ret: [u32; 4], data: &[u8]) -> Result {
        self.finish(why.code(), &ret, data)
    }

    fn token(&self) -> usize {
        self.raw.token as usize
    }
    fn finish(mut self, status: i32, ret: &[u32; 4], data: &[u8]) -> Result {
        let done = answer(self.raw.token, status, ret, data);
        self.raw.token = 0; // ответ дан: drop второго не пошлёт
        done
    }
}
impl Drop for Request {
    fn drop(&mut self) {
        if self.raw.token != 0 {
            let _ = answer(self.raw.token, Error::NO_OPERATION.code(), &[0; 4], &[]);
        }
    }
}
fn answer(token: u32, status: i32, ret: &[u32; 4], data: &[u8]) -> Result {
    unsafe { ask(abi::OS_SYS_REPLY, [token as usize, status as usize, ret.as_ptr() as usize, data.as_ptr() as usize, data.len()]) }.map(drop)
}

/// Порт клиента, в который можно слать события.
pub struct Sender(Handle);
impl Sender {
    /// Послать событие, не дожидаясь, пока его прочтут. Очередь полна — `FULL`, порт закрыт — `STOPPED`.
    pub fn post(&self, code: u32, arg: [u32; 4]) -> Result {
        unsafe { ask(abi::OS_SYS_POST, [self.0.number(), code as usize, arg.as_ptr() as usize, 0, 0]) }.map(drop)
    }
}

/// Имя из структуры ядра: текст с нулём в конце.
pub(crate) fn word(name: &[u8]) -> &str {
    let end = name.iter().position(|&byte| byte == 0).unwrap_or(name.len());
    core::str::from_utf8(&name[..end]).unwrap_or("?")
}
