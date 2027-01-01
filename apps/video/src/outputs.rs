//! Кнопка динамика управляет только потоком «Видео». После переподключения
//! наушники получают новый номер, поэтому сохраняем имя, как в «Музыке».
use crate::{Player, play};
use os::{
    Event, Port, Result, abi::*, alloc::{format, string::String, vec::Vec},
    menu::{Menu, Shown}, screen::Rect, settings::Settings, sound::{Output, Sound},
};

#[derive(Clone)]
pub enum Choice {
    Silent,
    Device(u32),
}

pub struct Outputs {
    sound: Sound,
    pub changes: Port,
    pub choices: Port,
    pub menu: Option<Shown<Choice>>,
    devices: Vec<Output>,
    name: String,
}

impl Outputs {
    pub fn open(settings: &Settings) -> Result<Self> {
        let sound = Sound::open()?;
        let changes = Port::new()?;
        let _ = sound.watch(&changes);
        let devices = sound.outputs().unwrap_or_default();
        let name = settings.get("videocard.output").unwrap_or_default();
        let list = Self { sound, changes, choices: Port::new()?, menu: None, devices, name };
        play::output(list.number(), false);
        Ok(list)
    }

    pub fn connect(&mut self) -> Result {
        self.sound = Sound::open()?;
        self.sound.watch(&self.changes)
    }

    fn number(&self) -> u32 {
        self.devices.iter().find(|d| d.name == self.name).map_or(0, |d| d.number)
    }

    fn refresh(&mut self) -> bool {
        let Ok(next) = self.sound.outputs() else { return false };
        if self.devices == next { return false }
        self.devices = next;
        play::output(self.number(), false);
        true
    }
}

impl Player {
    pub fn output_button(&self) -> Rect {
        Rect::new(self.size.0 / 2 + 108, self.size.1 - 54, 44, 40)
    }

    pub fn outputs_changed(&mut self) {
        if self.outputs.refresh() && self.outputs.menu.is_some() {
            self.output_menu(true);
        }
    }

    pub fn output_menu(&mut self, refresh: bool) {
        if !refresh { self.outputs.refresh(); }
        let silent = self.status.mute || self.status.volume == 0;
        let selected = self.outputs.number();
        let mut menu = Menu::new("", self.words.say("output"));
        menu.add(Choice::Silent, "mute", self.words.say("mute"), "M").now(silent);
        for dev in &self.outputs.devices {
            let (icon, name) = match dev.kind {
                AUDIO_DAC => ("dac", String::from(self.words.say("output.dac"))),
                AUDIO_SPEAKER => ("sound", format!("{} · Bluetooth", dev.name)),
                _ => ("headphones", format!("{} · Bluetooth", dev.name)),
            };
            let active = if selected == 0 { dev.current } else { selected == dev.number };
            menu.add(Choice::Device(dev.number), icon, &name, "").now(!silent && active);
        }
        let shown = if refresh {
            menu.refresh(self.window, &self.outputs.choices)
        } else {
            menu.under(self.window, self.output_button(), &self.outputs.choices)
        };
        if let Ok(shown) = shown { self.outputs.menu = Some(shown) }
        self.controls = true;
    }

    pub fn chosen(&mut self, event: &Event, settings: &Settings) {
        let Some(menu) = &self.outputs.menu else { return };
        if !menu.closed(event) { return }
        let choice = menu.chosen(event);
        self.outputs.menu = None;
        self.wake();
        self.controls = true;
        self.repaint = true;
        match choice {
            Some(Choice::Silent) => play::volume(self.status.volume, true),
            Some(Choice::Device(number)) => {
                let Some(dev) = self.outputs.devices.iter().find(|d| d.number == number) else { return };
                play::output(number, true);
                if self.outputs.name != dev.name {
                    self.outputs.name = dev.name.clone();
                    let _ = settings.set("videocard.output", &dev.name);
                }
            }
            None => {}
        }
    }
}
