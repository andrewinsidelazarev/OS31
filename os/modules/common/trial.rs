//! Настройки на пробу: с ними могла пропасть картинка или сеть, и человек ещё не сказал «Оставить».
//!
//! Прежние значения записаны рядом до того, как поставлены новые. Человек не ответил и выключил Evo, или программа «Настройки» кончилась раньше ответа —
//! при следующем запуске ОС прежнее вернётся само. Иначе экран, которого не видно, остался бы таким навсегда.
use os::{
    Error, Result,
    alloc::{
        format,
        string::{String, ToString},
        vec::Vec,
    },
    settings::Settings,
};

/// Настройка и её значение; `None` — такой настройки нет.
pub type Change = (String, Option<String>);

/// Запись: имя настройки, а ниже — её прежнее значение, если оно было.
const KEPT: &str = "preferences.trial.";

/// Запомнить прежние значения. Не вышло — менять нельзя.
#[allow(dead_code)] // оболочка только возвращает
pub fn begin(settings: &Settings, back: &[Change]) -> Result {
    for (number, (key, value)) in back.iter().enumerate() {
        let text = [Some(key.as_str()), value.as_deref()].into_iter().flatten().collect::<Vec<_>>().join("\n");
        if let Err(error) = settings.set(&format!("{KEPT}{number}"), &text) {
            end(settings);
            return Err(error);
        }
    }
    Ok(())
}
/// Решено: новое остаётся, или прежнее уже на месте.
#[allow(dead_code)]
pub fn end(settings: &Settings) {
    for one in settings.list(KEPT).unwrap_or_default() {
        if let Err(error) = settings.remove(&one.key) {
            os::error!("cannot forget {}: {error}", one.key);
        }
    }
}
/// Ответа так и не было: вернуть прежнее. Что не вернулось — остаётся записанным до следующего раза.
pub fn undo(settings: &Settings) {
    for one in settings.list(KEPT).unwrap_or_default() {
        let (key, value) = one.value.split_once('\n').map_or((one.value.as_str(), None), |(key, value)| (key, Some(value.to_string())));
        match put(settings, key, value.as_deref()) {
            Ok(()) => {
                os::info!("{key} was not confirmed: the former value is back");
                let _ = settings.remove(&one.key);
            }
            Err(error) => os::error!("cannot put {key} back: {error}"),
        }
    }
}
/// Записать настройку; `None` — убрать её.
pub fn put(settings: &Settings, key: &str, value: Option<&str>) -> Result {
    match value {
        Some(value) => settings.set(key, value),
        None => match settings.remove(key) {
            Err(Error::NOT_FOUND) => Ok(()),
            done => done,
        },
    }
}
