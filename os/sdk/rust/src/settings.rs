//! Настройки: служба `settings` (`abi/settings.h`). В описании модуля нужно `needs settings 1.0`.
//!
//! Ключ начинается с имени модуля-хозяина: `network.wifi.name` — настройка модуля `network`.
use crate::{Call, Error, Message, Port, PortId, Result, Service, abi::*, wipe};
use alloc::{string::String, vec, vec::Vec};

pub struct Settings(Service);

/// Настройка из списка. У чужой тайной значение пустое.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Setting {
    pub key: String,
    pub value: String,
    pub secret: bool,
}

/// Новости о нескольких группах настроек сразу. У каждой группы свой порт: служба перезапустилась — «ушла» приходит в каждый, и каждый
/// подписывается заново ровно один раз. С одним портом на всех подписок после каждого перезапуска становилось бы больше.
pub struct News(Vec<(&'static str, Port)>);
impl News {
    pub fn new(settings: &Settings, prefixes: &[&'static str]) -> Result<News> {
        let mut all = Vec::with_capacity(prefixes.len());
        for &prefix in prefixes {
            let port = Port::new()?;
            settings.watch(prefix, &port)?;
            all.push((prefix, port));
        }
        Ok(News(all))
    }
    /// Сообщение из порта `from` — о настройках? Тогда их пора прочитать заново.
    pub fn hears(&self, settings: &Settings, from: PortId, message: &Message) -> bool {
        let Some((prefix, port)) = self.0.iter().find(|(_, port)| port.id() == from) else { return false };
        if let Message::Gone(_) = message {
            let _ = settings.watch(prefix, port);
        }
        true
    }
}

fn text(bytes: &[u8]) -> Result<String> {
    core::str::from_utf8(bytes).map(String::from).map_err(|_| Error::BAD_VALUE)
}

impl Settings {
    pub fn open() -> Result<Settings> {
        Service::open("settings").map(Settings)
    }
    pub fn get(&self, key: &str) -> Result<String> {
        let mut value = vec![0; SETTINGS_VALUE_SIZE as usize];
        let answer = self.0.call(Call::new(SETTINGS_GET).send(key.as_bytes()).receive(&mut value))?;
        text(&value[..answer.size])
    }
    /// Записать настройку. Ответ «получилось» — значение уже на диске.
    pub fn set(&self, key: &str, value: &str) -> Result {
        self.put(key, value, 0)
    }
    /// Записать тайную настройку, например пароль: прочитать её сможет только хозяин.
    pub fn set_secret(&self, key: &str, value: &str) -> Result {
        self.put(key, value, SETTINGS_SECRET)
    }
    pub fn remove(&self, key: &str) -> Result {
        self.0.call(Call::new(SETTINGS_REMOVE).send(key.as_bytes())).map(drop)
    }
    /// Все настройки, ключ которых начинается с `prefix`.
    pub fn list(&self, prefix: &str) -> Result<Vec<Setting>> {
        let (mut found, mut pair) = (Vec::new(), vec![0; (SETTINGS_KEY_SIZE + SETTINGS_VALUE_SIZE) as usize + 1]);
        loop {
            let answer = match self.0.call(Call::new(SETTINGS_LIST).args([found.len() as u32, 0, 0, 0]).send(prefix.as_bytes()).receive(&mut pair)) {
                Err(Error::NOT_FOUND) => return Ok(found),
                other => other?,
            };
            let mut parts = pair[..answer.size].splitn(2, |&byte| byte == 0);
            let mut next = || text(parts.next().unwrap_or(&[]));
            found.push(Setting { key: next()?, value: next()?, secret: answer.ret[0] & SETTINGS_SECRET != 0 });
        }
    }
    /// При каждой перемене настроек с этим началом ключа в порт придёт событие `SETTINGS_CHANGED`.
    pub fn watch(&self, prefix: &str, port: &Port) -> Result {
        self.0.watch(SETTINGS_WATCH, prefix.as_bytes(), port)
    }

    fn put(&self, key: &str, value: &str, flags: u32) -> Result {
        let mut order = [key, value].join("\0").into_bytes();
        let done = self.0.call(Call::new(SETTINGS_SET).args([flags, 0, 0, 0]).send(&order)).map(drop);
        wipe(&mut order); // здесь мог быть пароль
        done
    }
}
