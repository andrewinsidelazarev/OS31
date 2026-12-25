//! Сочетание клавиш, которым переключают язык ввода: как оно записано в настройке, годится ли и подходит ли к нажатому.
//!
//! В НАСТРОЙКЕ — слова через черту: `ctrl-shift`, `gui-space`, `ctrl-key58`, `rctrl`. Сначала клавиши, которые держат, потом та, которую
//! нажимают; её может и не быть.
//!
//! ДВА ВИДА. Только `Shift`, `Ctrl` и подобные: язык сменится, когда их отпустят, если между делом не нажали ничего другого, — иначе не
//! набрать `Ctrl + Shift + S`. С обычной клавишей: сразу, как только её нажали.
use os::{
    abi::*,
    alloc::{
        format,
        string::{String, ToString},
        vec::Vec,
    },
};

/// Клавиши, которые держат: слово и какие из восьми подходят. Бит — код клавиши минус `INPUT_KEY_LEFT_CTRL`.
/// `alt` — только левый: правый на многих раскладках даёт третий знак, поэтому у него своё слово.
const HOLD: [(&str, u8); 10] = [
    ("ctrl", 0x11),
    ("shift", 0x22),
    ("alt", 0x04),
    ("altgr", 0x40),
    ("gui", 0x88),
    ("lctrl", 0x01),
    ("rctrl", 0x10),
    ("lshift", 0x02),
    ("rshift", 0x20),
    ("lalt", 0x04),
];
const CTRL: u8 = 0x11;
const ALT: u8 = 0x04;
pub const GUI: u8 = 0x88;

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Chord {
    /// Номера слов из `HOLD`.
    hold: Vec<usize>,
    /// Код обычной клавиши или 0.
    pub key: u8,
}
#[allow(dead_code)] // служба ввода только читает, «Настройки» ещё и записывают
impl Chord {
    /// Из настройки. `None` — не разобрать или так переключать нельзя.
    pub fn read(text: &str) -> Option<Chord> {
        let mut chord = Chord::default();
        for word in text.split('-') {
            if chord.key != 0 {
                return None; // после обычной клавиши ничего нет
            }
            match (HOLD.iter().position(|(name, _)| *name == word), word) {
                (Some(number), _) => chord.hold.push(number),
                (_, "space") => chord.key = INPUT_KEY_SPACE as u8,
                (_, "caps") => chord.key = INPUT_KEY_CAPS as u8,
                _ => chord.key = word.strip_prefix("key")?.parse().ok().filter(|&key| key != 0)?,
            }
        }
        chord.good().then_some(chord)
    }
    /// Из того, что нажато: `held` — какие из восьми держат, `key` — обычная клавиша или 0.
    pub fn of(held: u8, key: u8) -> Chord {
        let mut hold: Vec<usize> = (0..5).filter(|&number| HOLD[number].1 & held != 0).collect();
        // Одна-единственная: тогда важно, левая она или правая.
        if key == 0 && hold.len() == 1 && held.count_ones() == 1 {
            hold = HOLD.iter().rposition(|(_, keys)| *keys == held).into_iter().chain(hold.into_iter().filter(|_| held & GUI != 0)).collect();
        }
        Chord { hold, key }
    }
    pub fn write(&self) -> String {
        let mut words: Vec<String> = self.hold.iter().map(|&number| HOLD[number].0.into()).collect();
        match u32::from(self.key) {
            0 => {}
            INPUT_KEY_SPACE => words.push("space".into()),
            INPUT_KEY_CAPS => words.push("caps".into()),
            key => words.push(format!("key{key}")),
        }
        words.join("-")
    }
    fn keys(&self) -> u8 {
        self.hold.iter().fold(0, |keys, &number| keys | HOLD[number].1)
    }
    /// Можно ли так переключать: сочетание не должно отбирать клавишу, которой печатают, и клавишу Windows — она вызывает «Пуск».
    pub fn good(&self) -> bool {
        let typing = !matches!(u32::from(self.key), INPUT_KEY_CAPS..=INPUT_KEY_PAUSE);
        match self.key {
            0 => !self.hold.is_empty() && self.keys() & !GUI != 0,
            _ if u32::from(self.key) >= INPUT_KEY_LEFT_CTRL => false,
            _ => !typing || self.keys() & (CTRL | ALT | GUI) != 0,
        }
    }
    /// Держат ли сейчас ровно те клавиши, которые нужны.
    pub fn held(&self, held: u8) -> bool {
        self.hold.iter().all(|&number| HOLD[number].1 & held != 0) && held & !self.keys() == 0
    }
    /// Для человека: «Ctrl + Alt», «правый Ctrl». `say` переводит слова `key.right` и `key.space`.
    pub fn name(&self, say: impl Fn(&'static str) -> &'static str) -> String {
        let hold = self.hold.iter().map(|&number| match HOLD[number].0 {
            "ctrl" => "Ctrl".into(),
            "shift" => "Shift".into(),
            "alt" => "Alt".into(),
            "gui" => "Win".into(),
            "altgr" => format!("{} Alt", say("key.right")),
            "lctrl" => format!("{} Ctrl", say("key.left")),
            "rctrl" => format!("{} Ctrl", say("key.right")),
            "lshift" => format!("{} Shift", say("key.left")),
            "rshift" => format!("{} Shift", say("key.right")),
            _ => format!("{} Alt", say("key.left")),
        });
        let mut words: Vec<String> = hold.collect();
        if self.key != 0 {
            words.push(key_name(self.key.into(), say));
        }
        words.join(" + ")
    }
}
fn key_name(key: u32, say: impl Fn(&'static str) -> &'static str) -> String {
    const NAMES: [&str; 13] = ["Enter", "Esc", "Backspace", "Tab", "", "-", "=", "[", "]", "\\", "\\", ";", "'"];
    const MORE: [&str; 13] = ["Print Screen", "Scroll Lock", "Pause", "Insert", "Home", "Page Up", "Delete", "End", "Page Down", "→", "←", "↓", "↑"];
    match key {
        INPUT_KEY_SPACE => say("key.space").into(),
        INPUT_KEY_A..INPUT_KEY_1 => char::from(b'A' + (key - INPUT_KEY_A) as u8).to_string(),
        INPUT_KEY_1..=INPUT_KEY_0 => ((key - INPUT_KEY_1 + 1) % 10).to_string(),
        INPUT_KEY_ENTER..=52 => NAMES[(key - INPUT_KEY_ENTER) as usize].into(),
        53..=56 => ["`", ",", ".", "/"][key as usize - 53].into(),
        INPUT_KEY_CAPS => "Caps Lock".into(),
        INPUT_KEY_F1..=INPUT_KEY_F12 => format!("F{}", key - INPUT_KEY_F1 + 1),
        INPUT_KEY_PRINT..=INPUT_KEY_UP => MORE[(key - INPUT_KEY_PRINT) as usize].into(),
        _ => format!("№ {key}"),
    }
}
