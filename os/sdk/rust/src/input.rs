//! Клавиатуры, мыши, джойстики — служба `input` (`abi/input.h`). В описании модуля нужно `needs input 1.0` и `right input`.
//!
//! Программе с окном это не нужно: клавиши и мышь ей присылает служба `screen`, когда окно впереди.
use crate::{Call, Port, Result, Service, abi::*, screen::Key};
use alloc::{string::String, vec::Vec};

pub struct Devices(Service);
impl Devices {
    pub fn open() -> Result<Devices> {
        Service::open("input").map(Devices)
    }
    /// События всех устройств, нынешних и будущих, — в этот порт.
    pub fn listen(&self, port: &Port) -> Result {
        self.0.watch(INPUT_LISTEN, &[], port)
    }
    /// Только новости: сменился язык, появилось или пропало устройство. Права на это не нужны.
    pub fn watch(&self, port: &Port) -> Result {
        self.0.watch(INPUT_WATCH, &[], port)
    }
    /// Что включено у клавиатуры, на которой печатают: её номер (0 — клавиатур нет) и `INPUT_LIGHT_NUM`, `INPUT_LIGHT_CAPS`.
    /// С версии 1.4 интерфейса. Нужно там, где набранного не видно: у поля с паролем.
    pub fn locks(&self) -> Result<(u32, u32)> {
        self.0.call(Call::new(INPUT_LOCKS)).map(|answer| (answer.ret[0], answer.ret[1]))
    }
    /// Язык ввода сейчас.
    pub fn language(&self) -> Result<u32> {
        self.0.call(Call::new(INPUT_LANGUAGE)).map(|answer| answer.ret[0])
    }
    /// Метка этого языка, маленькими буквами: `ru`.
    pub fn mark(&self) -> Result<String> {
        let mut mark = [0; INPUT_MARK_SIZE as usize];
        let size = self.0.call(Call::new(INPUT_LANGUAGE).receive(&mut mark))?.size;
        Ok(String::from_utf8_lossy(&mark[..size]).trim_end_matches('\0').into())
    }
    /// Сменить его. Нужно право `input.language` или `input`.
    pub fn set_language(&self, language: u32) -> Result {
        self.0.call(Call::new(INPUT_LANGUAGE).args([1, language, 0, 0])).map(drop)
    }
    /// Следующий по порядку.
    pub fn next_language(&self) -> Result {
        self.0.call(Call::new(INPUT_LANGUAGE).args([2, 0, 0, 0])).map(drop)
    }
    /// Раскладка ли это: спрашивают до того, как записать её в `input.own`. С версии 1.5 интерфейса.
    pub fn check(&self, text: &str) -> Result {
        self.0.call(Call::new(INPUT_CHECK).send(text.as_bytes())).map(drop)
    }
    /// Все раскладки, которые знает ОС.
    pub fn layouts(&self) -> Vec<Layout> {
        let read = |index| {
            let mut text = [0; (INPUT_MARK_SIZE + INPUT_NAME_SIZE) as usize];
            let answer = self.0.call(Call::new(INPUT_LAYOUTS).args([index, 0, 0, 0]).receive(&mut text)).ok()?;
            let text = String::from_utf8_lossy(&text[..answer.size]);
            let (mark, name) = text.split_once('\0')?;
            Some(Layout { number: answer.ret[0], place: answer.ret[1], mark: mark.into(), name: name.into() })
        };
        (0..).map_while(read).collect()
    }
    /// Какие устройства есть сейчас.
    pub fn list(&self) -> impl Iterator<Item = Device> {
        (0..).map_while(|index| {
            let mut name = [0; INPUT_NAME_SIZE as usize];
            let answer = self.0.call(Call::new(INPUT_DEVICES).args([index, 0, 0, 0]).receive(&mut name)).ok()?;
            let [number, kind, marks, _] = answer.ret;
            Some(Device { number, kind, marks, name: String::from_utf8_lossy(&name[..answer.size]).into_owned() })
        })
    }
}
/// Раскладка: номер языка, место среди выбранных с единицы (0 — не выбран), метка и название.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Layout {
    pub number: u32,
    pub place: u32,
    pub mark: String,
    pub name: String,
}
/// Клавиатура, мышь, джойстик: `kind` — `INPUT_KEYBOARD`…, `marks` — `INPUT_REPEATS`, `INPUT_COARSE`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Device {
    pub number: u32,
    pub kind: u32,
    pub marks: u32,
    pub name: String,
}
/// Клавиша из события `INPUT_EV_KEY`. `number` — номер клавиатуры.
pub fn key(event: crate::Event) -> Option<Key> {
    (event.code == INPUT_EV_KEY).then(|| Key::of(event.arg[0], event.arg[1], event.arg[2]))
}
