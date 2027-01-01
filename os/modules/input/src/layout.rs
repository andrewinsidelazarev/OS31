//! Раскладки: какой знак на какой клавише. Каждая — текстовый файл в `layouts`; как его писать — в `layouts/en.txt`.
use os::{
    abi::*,
    alloc::{string::String, vec, vec::Vec},
};

/// Свои раскладки ОС. Место в списке — номер языка в `abi/input.h`, поэтому новые дописывают в конец.
const FILES: [&str; 9] = [
    include_str!("../layouts/en.txt"),
    include_str!("../layouts/ru.txt"),
    include_str!("../layouts/it.txt"),
    include_str!("../layouts/gb.txt"),
    include_str!("../layouts/de.txt"),
    include_str!("../layouts/fr.txt"),
    include_str!("../layouts/es.txt"),
    include_str!("../layouts/uk.txt"),
    include_str!("../layouts/be.txt"),
];

/// Сколько клавиш в каждом из четырёх рядов файла и какие они (коды USB HID).
const ROWS: [usize; 4] = [13, 12, 12, 11];
const KEYS: usize = 48;
#[rustfmt::skip]
const CODES: [u8; KEYS] = [
    53, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 45, 46,
    20, 26, 8, 21, 23, 28, 24, 12, 18, 19, 47, 48,
    4, 22, 7, 9, 10, 11, 13, 14, 15, 51, 52, 49,
    100, 29, 27, 6, 25, 5, 17, 16, 54, 55, 56,
];

/// Знак на клавише.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sign {
    #[default]
    None,
    Char(char),
    /// Ждёт следующей буквы и садится на неё.
    Accent(char),
}

/// Что нажато вместе с клавишей.
#[derive(Clone, Copy)]
pub enum Level {
    Plain,
    Shift,
    AltGr,
    Both,
}

pub struct Layout {
    pub mark: String,
    pub name: String,
    /// Четыре ряда знаков — по одному на каждый [`Level`]. Они большие, поэтому лежат в общей памяти, а не на стеке.
    signs: Vec<[Sign; KEYS]>,
    /// Буквы — латинские: сочетания с Ctrl берут знак с неё, а не с английской.
    pub latin: bool,
}

impl Layout {
    /// Разобрать файл раскладки. `None` — в нём ошибка.
    pub fn read(text: &str) -> Option<Layout> {
        let mut layout = Layout { mark: String::new(), name: String::new(), signs: vec![[Sign::None; KEYS]; 4], latin: false };
        let (mut level, mut filled) = (4, [0; 4]);
        for line in text.lines().map(str::trim_end) {
            // Строка с решётки — пояснение, если это не ряд знаков: у немецкой ряд решёткой кончается, но ни у одной не начинается.
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(mark) = line.strip_prefix("mark ") {
                layout.mark = mark.trim().into();
            } else if let Some(name) = line.strip_prefix("name ") {
                layout.name = name.trim().into();
            } else if let Some(next) = ["plain", "shift", "altgr", "both"].iter().position(|word| *word == line) {
                level = next;
            } else {
                let from = *filled.get(level)?;
                let row = ROWS.iter().scan(0, |sum, size| Some(core::mem::replace(sum, *sum + size))).position(|start| start == from)?;
                let signs = line.split_whitespace().map(sign).collect::<Option<Vec<Sign>>>()?;
                layout.signs[level].get_mut(from..from + ROWS[row]).filter(|place| place.len() == signs.len())?.copy_from_slice(&signs);
                filled[level] += ROWS[row];
            }
        }
        let whole = filled[0] == KEYS && filled[1] == KEYS && filled[2..].iter().all(|count| [0, KEYS].contains(count));
        let named = (1..INPUT_MARK_SIZE as usize).contains(&layout.mark.len()) && (1..INPUT_NAME_SIZE as usize).contains(&layout.name.len());
        layout.latin = (INPUT_KEY_A..INPUT_KEY_A + 26).all(|code| matches!(layout.sign(code as u8, Level::Plain), Sign::Char(' '..='~')));
        (whole && named && !layout.mark.contains(' ')).then_some(layout)
    }
    /// Знак на клавише. Пробела в файлах раскладок нет: там он отделяет знаки друг от друга. На всех языках он один и тот же, поэтому
    /// стоит здесь. С правым Alt знака у него нет.
    pub fn sign(&self, code: u8, level: Level) -> Sign {
        if u32::from(code) == INPUT_KEY_SPACE {
            return if matches!(level, Level::Plain | Level::Shift) { Sign::Char(' ') } else { Sign::None };
        }
        let code = if code == 50 { 49 } else { code }; // клавиша перед Enter на европейских клавиатурах: код другой, место то же
        CODES.iter().position(|&key| key == code).map_or(Sign::None, |key| self.signs[level as usize][key])
    }
    /// Знак с Caps Lock: он действует только на буквы. Буква на Shift может быть и другая (è и é): заглавной тогда становится та, что нажата.
    pub fn with_caps(&self, code: u8, shift: bool) -> Sign {
        let (plain, shifted) = (self.sign(code, Level::Plain), self.sign(code, Level::Shift));
        match if shift { shifted } else { plain } {
            Sign::Char(sign) if sign.is_alphabetic() => Sign::Char(other_case(sign)),
            other => other,
        }
    }
}
fn sign(text: &str) -> Option<Sign> {
    let mut chars = text.chars();
    let sign = match (chars.next()?, chars.next()) {
        ('␣', None) => Sign::None,
        ('◌', Some(accent)) => Sign::Accent(accent),
        (one, None) => Sign::Char(one),
        _ => return None,
    };
    chars.next().is_none().then_some(sign)
}
/// Прописная из строчной и наоборот. У ß прописной из одного знака нет — остаётся собой.
fn other_case(sign: char) -> char {
    let one = |mut all: core::char::ToUppercase| all.next().filter(|_| all.next().is_none());
    if sign.is_lowercase() { one(sign.to_uppercase()).unwrap_or(sign) } else { sign.to_lowercase().next().unwrap_or(sign) }
}

/// Буква со знаком над ней; `None` — такой нет.
pub fn join(accent: char, letter: char) -> Option<char> {
    let (from, to) = match accent {
        '´' => ("aeiouyclnrsz", "áéíóúýćĺńŕśź"),
        '`' => ("aeiou", "àèìòù"),
        '^' => ("aeiouwycghjs", "âêîôûŵŷĉĝĥĵŝ"),
        '¨' => ("aeiouy", "äëïöüÿ"),
        '~' => ("anoiu", "ãñõĩũ"),
        _ => return None,
    };
    let small = letter.to_ascii_lowercase();
    let found = from.chars().zip(to.chars()).find(|pair| pair.0 == small)?.1;
    Some(if small == letter { found } else { other_case(found) })
}

/// Все раскладки: свои, а последней — та, что человек дал в настройке `input.own`.
pub struct Layouts(Vec<Layout>);
impl Layouts {
    pub fn new() -> Layouts {
        Layouts(FILES.iter().filter_map(|text| Layout::read(text)).collect())
    }
    /// Сменить свою раскладку пользователя. `false` — в тексте ошибка: её нет в списке.
    pub fn own(&mut self, text: &str) -> bool {
        self.0.truncate(FILES.len());
        if text.is_empty() {
            return true;
        }
        let layout = Layout::read(text).map(|layout| Layout { mark: "own".into(), ..layout });
        layout.map(|layout| self.0.push(layout)).is_some()
    }
    pub fn get(&self, number: u32) -> Option<&Layout> {
        self.0.get(number as usize)
    }
    pub fn english(&self) -> &Layout {
        &self.0[INPUT_ENGLISH as usize]
    }
    pub fn find(&self, mark: &str) -> Option<u32> {
        self.0.iter().position(|layout| layout.mark == mark).map(|number| number as u32)
    }
}
