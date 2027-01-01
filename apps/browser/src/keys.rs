//! Клавиши: как их зовут у ОС и как — на страницах сайтов.
//!
//! Скрипту о клавише говорят три вещи: знак или имя (`key`: «я», «Enter»), место на клавиатуре (`code`: `KeyZ`) и старый номер (`keyCode`), на
//! который до сих пор смотрят многие сайты.
use os::{
    abi::*,
    alloc::{format, string::String},
    screen::Key,
};

/// Имя, место и номер. `None` — такой клавиши страницы не знают.
pub fn named(key: &Key) -> Option<(String, String, i32)> {
    let fixed = |name: &str, code: &str, number: i32| Some((String::from(name), String::from(code), number));
    let sign = |code: String, number: i32| {
        let name = key.sign.map_or_else(String::new, |sign| format!("{sign}"));
        Some((if name.is_empty() { String::from("Unidentified") } else { name }, code, number))
    };
    const MARKS: [(&str, i32); 12] =
        [("Minus", 189), ("Equal", 187), ("BracketLeft", 219), ("BracketRight", 221), ("Backslash", 220), ("Backslash", 220), ("Semicolon", 186), ("Quote", 222), ("Backquote", 192), ("Comma", 188), ("Period", 190), ("Slash", 191)];
    const PAD: [(&str, i32); 16] = [
        ("NumpadDivide", 111), ("NumpadMultiply", 106), ("NumpadSubtract", 109), ("NumpadAdd", 107), ("NumpadEnter", 13), ("Numpad1", 97), ("Numpad2", 98), ("Numpad3", 99), ("Numpad4", 100),
        ("Numpad5", 101), ("Numpad6", 102), ("Numpad7", 103), ("Numpad8", 104), ("Numpad9", 105), ("Numpad0", 96), ("NumpadDecimal", 110),
    ];
    let last_letter = INPUT_KEY_A + 25;
    match key.code {
        code @ INPUT_KEY_A.. if code <= last_letter => {
            let letter = (b'A' + (code - INPUT_KEY_A) as u8) as char;
            sign(format!("Key{letter}"), letter as i32)
        }
        code @ INPUT_KEY_1..=INPUT_KEY_0 => {
            let digit = (code - INPUT_KEY_1 + 1) % 10;
            sign(format!("Digit{digit}"), 48 + digit as i32)
        }
        INPUT_KEY_ENTER => fixed("Enter", "Enter", 13),
        INPUT_KEY_ESC => fixed("Escape", "Escape", 27),
        INPUT_KEY_BACKSPACE => fixed("Backspace", "Backspace", 8),
        INPUT_KEY_TAB => fixed("Tab", "Tab", 9),
        INPUT_KEY_SPACE => fixed(" ", "Space", 32),
        code @ 45..=56 => {
            let (name, number) = MARKS[(code - 45) as usize];
            sign(name.into(), number)
        }
        code @ INPUT_KEY_F1..=INPUT_KEY_F12 => {
            let name = format!("F{}", code - INPUT_KEY_F1 + 1);
            Some((name.clone(), name, 112 + (code - INPUT_KEY_F1) as i32))
        }
        INPUT_KEY_INSERT => fixed("Insert", "Insert", 45),
        INPUT_KEY_HOME => fixed("Home", "Home", 36),
        INPUT_KEY_PAGE_UP => fixed("PageUp", "PageUp", 33),
        INPUT_KEY_DELETE => fixed("Delete", "Delete", 46),
        INPUT_KEY_END => fixed("End", "End", 35),
        INPUT_KEY_PAGE_DOWN => fixed("PageDown", "PageDown", 34),
        INPUT_KEY_RIGHT => fixed("ArrowRight", "ArrowRight", 39),
        INPUT_KEY_LEFT => fixed("ArrowLeft", "ArrowLeft", 37),
        INPUT_KEY_DOWN => fixed("ArrowDown", "ArrowDown", 40),
        INPUT_KEY_UP => fixed("ArrowUp", "ArrowUp", 38),
        INPUT_KEY_PAD_ENTER => fixed("Enter", "NumpadEnter", 13),
        code @ INPUT_KEY_PAD_SLASH..=INPUT_KEY_PAD_DOT => {
            let (name, number) = PAD[(code - INPUT_KEY_PAD_SLASH) as usize];
            // При выключенном Num Lock знака нет, а есть действие.
            let act = match code - INPUT_KEY_PAD_SLASH {
                5 => ("End", 35),
                6 => ("ArrowDown", 40),
                7 => ("PageDown", 34),
                8 => ("ArrowLeft", 37),
                10 => ("ArrowRight", 39),
                11 => ("Home", 36),
                12 => ("ArrowUp", 38),
                13 => ("PageUp", 33),
                14 => ("Insert", 45),
                15 => ("Delete", 46),
                _ => return sign(name.into(), number),
            };
            if key.sign.is_some() { sign(name.into(), number) } else { fixed(act.0, name, act.1) }
        }
        INPUT_KEY_LEFT_CTRL => fixed("Control", "ControlLeft", 17),
        INPUT_KEY_LEFT_SHIFT => fixed("Shift", "ShiftLeft", 16),
        INPUT_KEY_LEFT_ALT => fixed("Alt", "AltLeft", 18),
        INPUT_KEY_RIGHT_CTRL => fixed("Control", "ControlRight", 17),
        INPUT_KEY_RIGHT_SHIFT => fixed("Shift", "ShiftRight", 16),
        _ => None,
    }
}
/// Зажатые Ctrl, Shift, Alt и Windows — одним числом, как их ждёт страница.
pub fn bits(key: &Key) -> i32 {
    i32::from(key.ctrl) | i32::from(key.shift) << 1 | i32::from(key.alt) << 2 | i32::from(key.gui) << 3
}
