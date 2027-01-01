//! Настройки в файле: перенести на другую плату или вернуть, как было.
//!
//! ```text
//! # OS31 settings: 2
//! screen.theme = light
//! shell.folder = /evo/Фото
//! ```
//!
//! В первой строке — сколько настроек дальше. По этому числу и по концу последней строки видно, что файл дошёл целым: сохранение могли прервать, вынув карту.
//!
//! ВЕРНУТЬ — значит вернуть состояние, а не добавить: чего при сохранении не было, того не станет. Поэтому дело делается целиком или никак. Файл
//! сначала читается весь; одна настройка не записалась — прежние возвращаются все. Файлы, сохранённые до версии 0.3.4, числа не знают; по такому не понять, чего в
//! нём нет намеренно, поэтому он только добавляет.
use crate::{
    trial::{Change, put},
    work::portable,
};
use os::{
    Result,
    abi::OS_TITLE,
    alloc::{format, string::String, vec::Vec},
    settings::{Setting, Settings},
};

/// С этими картинка или сеть может пропасть, и человек не сможет нажать «Вернуть»: их меняет окно и ждёт ответа 15 секунд. Порядок важен: адрес — последний из сетевых,
/// по нему служба решает, что пора жить своим умом.
pub const RISKY: [&str; 5] = ["net.wifi.gateway", "net.wifi.dns", "net.wifi.address", "screen.size", "screen.hz"];

fn kept(settings: &Settings) -> Result<Vec<Setting>> {
    let mut all = settings.list("")?;
    all.retain(|one| portable(&one.key));
    Ok(all)
}

/// Файл с настройками. Тайных в нём нет.
pub fn pack(settings: &Settings) -> Result<String> {
    let mut all = kept(settings)?;
    all.retain(|one| !one.secret);
    let mut text = format!("# {OS_TITLE} settings: {}\n", all.len());
    for one in &all {
        text += &format!("{} = {}\n", one.key, one.value.replace('\\', "\\\\").replace('\n', "\\n"));
    }
    Ok(text)
}
/// Обратно: `\n` — новая строка, `\\` — сама черта. Идём по тексту один раз: замена в два приёма приняла бы путь `C:\new` за новую строку.
fn unpack(value: &str) -> String {
    let (mut text, mut letters) = (String::with_capacity(value.len()), value.chars());
    while let Some(letter) = letters.next() {
        match (letter, letters.as_str().chars().next()) {
            ('\\', Some('n')) => text.push('\n'),
            ('\\', Some('\\')) => text.push('\\'),
            _ => {
                text.push(letter);
                continue;
            }
        }
        letters.next();
    }
    text
}

/// Что было в файле.
pub struct Copy {
    all: Vec<(String, String)>,
    /// В файле всё состояние: чего в нём нет, того быть не должно.
    whole: bool,
}
impl Copy {
    /// Ошибка — ключ слов о том, что с файлом не так.
    pub fn read(text: &str) -> core::result::Result<Copy, &'static str> {
        let (first, rest) = text.split_once('\n').ok_or("restore.bad")?;
        let number = first.trim_end().strip_prefix(&format!("# {OS_TITLE} settings")).ok_or("restore.bad")?;
        let all: Vec<_> = rest.lines().filter_map(|line| line.split_once(" = ")).map(|(key, value)| (String::from(key), unpack(value))).collect();
        let whole = !number.is_empty();
        if whole {
            let number: usize = number.strip_prefix(": ").and_then(|number| number.parse().ok()).ok_or("restore.bad")?;
            if number != all.len() || !text.ends_with('\n') {
                return Err("restore.cut");
            }
        } else if all.is_empty() {
            return Err("restore.bad");
        }
        Ok(Copy { all, whole })
    }
    /// Что изменится: сперва новое, потом прежнее, в том же порядке. Пароль, который ОС уже хранит, файлом не заменить: в файлах их не бывает.
    fn changes(&self, now: &[Setting]) -> (Vec<Change>, Vec<Change>) {
        let old = |key: &str| now.iter().find(|one| one.key == key);
        let mut new: Vec<Change> = Vec::new();
        for (key, value) in self.all.iter().filter(|(key, _)| portable(key)) {
            if old(key).is_none_or(|one| !one.secret && one.value != *value) {
                new.push((key.clone(), Some(value.clone())));
            }
        }
        for one in now.iter().filter(|one| self.whole && !one.secret && !self.all.iter().any(|(key, _)| *key == one.key)) {
            new.push((one.key.clone(), None));
        }
        let back = new.iter().map(|(key, _)| (key.clone(), old(key).map(|one| one.value.clone()))).collect();
        (new, back)
    }
    /// Записать всё, кроме рискованного. Ответ — рискованное, которое ещё предстоит записать, и прежнее, если всё это придётся вернуть.
    pub fn apply(&self, settings: &Settings) -> Result<(Vec<Change>, Vec<Change>)> {
        let (new, back) = self.changes(&kept(settings)?);
        let (mut risky, safe): (Vec<Change>, Vec<Change>) = new.into_iter().partition(|(key, _)| RISKY.contains(&&**key));
        risky.sort_by_key(|(key, _)| RISKY.iter().position(|one| one == key));
        for (number, (key, value)) in safe.iter().enumerate() {
            if let Err(error) = put(settings, key, value.as_deref()) {
                for (key, _) in &safe[..number] {
                    let old = back.iter().find(|(one, _)| one == key).and_then(|(_, value)| value.as_deref());
                    if let Err(error) = put(settings, key, old) {
                        os::error!("cannot put {key} back: {error}");
                    }
                }
                return Err(error);
            }
        }
        Ok((risky, back))
    }
}
