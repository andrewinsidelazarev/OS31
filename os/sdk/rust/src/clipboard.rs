//! Буфер обмена — служба `clipboard` (`abi/clipboard.h`): один на всю систему. В описании модуля — `wants clipboard 1.0`.
//!
//! «Копировать» в одной программе, «вставить» в другой:
//!
//! ```ignore
//! clipboard::put_text("192.168.1.50")?;            // положить текст
//! if let Some(text) = clipboard::text() { … }       // взять текст; список файлов придёт путями, каждый на своей строке
//! clipboard::put_files(&paths, false)?;             // положить файлы; true — «вырезать»: вставка их переместит
//! if let Some((paths, cut)) = clipboard::files() { … }
//! ```
//!
//! Службы может не быть (её остановили или ещё не запустили) — тогда положить не получится, а взять будет нечего.
//! Тайное в буфер не кладут: взять оттуда может любая программа.
use crate::{Call, Port, Result, Service, abi::*};
use alloc::{string::String, vec, vec::Vec};

fn service() -> Result<Service> {
    Service::open("clipboard")
}
/// Положить текст. Пустой — очистить буфер.
pub fn put_text(text: &str) -> Result {
    service()?.call(Call::new(CLIPBOARD_PUT).args([CLIPBOARD_TEXT, 0, 0, 0]).send(text.as_bytes())).map(drop)
}
/// Положить файлы и папки — их полные пути. `cut` — они вырезаны: тот, кто вставит, переместит их и очистит буфер.
pub fn put_files(paths: &[String], cut: bool) -> Result {
    let kind = CLIPBOARD_FILES | if cut { CLIPBOARD_CUT } else { 0 };
    service()?.call(Call::new(CLIPBOARD_PUT).args([kind, 0, 0, 0]).send(paths.join("\n").as_bytes())).map(drop)
}
/// Очистить буфер: вырезанное вставлено, и во второй раз вставлять уже нечего.
pub fn clear() -> Result {
    put_text("")
}
/// Что лежит в буфере, если это то, что нужно: `what` — `CLIPBOARD_TEXT`, `CLIPBOARD_FILES` или 0 — что есть.
/// Ответ — вид содержимого с пометкой `CLIPBOARD_CUT` и оно само.
fn get(what: u32) -> Option<(u32, String)> {
    let service = service().ok()?;
    let mut data = vec![0; CLIPBOARD_LIMIT as usize];
    let answer = service.call(Call::new(CLIPBOARD_GET).args([what, 0, 0, 0]).receive(&mut data)).ok()?;
    if answer.ret[0] == 0 {
        return None;
    }
    data.truncate(answer.size);
    String::from_utf8(data).ok().map(|text| (answer.ret[0], text))
}
/// Текст из буфера. Если там файлы — их пути, каждый на своей строке: так путь файла вставляют в консоль или в поле.
pub fn text() -> Option<String> {
    get(CLIPBOARD_TEXT).map(|(_, text)| text)
}
/// Файлы из буфера и вырезаны ли они. Там текст или пусто — `None`.
pub fn files() -> Option<(Vec<String>, bool)> {
    let (kind, text) = get(CLIPBOARD_FILES)?;
    let paths: Vec<String> = text.lines().filter(|path| !path.is_empty()).map(String::from).collect();
    (!paths.is_empty()).then_some((paths, kind & CLIPBOARD_CUT != 0))
}
/// Подписка на перемены: в порт приходит `CLIPBOARD_EV_CHANGED`, когда в буфер положат другое или его очистят.
///
/// Подписку служба помнит, пока жива связь с ней, поэтому связь лежит здесь: пока есть `Watch`, есть и подписка. Порвётся связь — служба
/// подписку снимет, а в порт придёт `Message::Gone`, как будто она остановилась.
pub struct Watch(Service);
impl Watch {
    pub fn new(port: &Port) -> Result<Watch> {
        let watch = Watch(service()?);
        watch.again(port)?;
        Ok(watch)
    }
    /// Служба запущена заново и о нас не помнит: подписаться ещё раз.
    pub fn again(&self, port: &Port) -> Result {
        self.0.watch(CLIPBOARD_WATCH, &[], port)
    }
}
