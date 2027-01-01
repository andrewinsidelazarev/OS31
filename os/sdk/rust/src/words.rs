//! Слова программы на языке, который человек выбрал в настройках (`shell.language`).
//!
//! Язык — один текстовый файл рядом с программой: в строке ключ, пробел и слова. Нет строки в нём — берётся английская: новый
//! язык можно добавлять по частям. Решётка в начале строки — пояснение.
use crate::settings::Settings;
use alloc::{format, string::String};

/// Язык: метка и его собственное имя, чтобы каждый нашёл свой.
pub struct Language {
    pub mark: &'static str,
    pub name: &'static str,
    pub words: &'static str,
}

/// Все языки программы и выбранный. Первый — английский: он запасной.
#[derive(Clone, Copy)]
pub struct Words {
    pub all: &'static [Language],
    pub now: usize,
}
impl Words {
    pub const fn new(all: &'static [Language]) -> Words {
        Words { all, now: 0 }
    }
    /// Сколько это байтов, словами: «2,9 КБ», «439 КБ», «25,5 ГБ». Одно правило на всю систему: файл должен весить одинаково, где бы его ни
    /// показали. Меньше сотни — с одним знаком после запятой, если это не ноль; округление — к ближайшему. Нужны слова `b`, `kb`, `mb`, `gb` и `point`.
    pub fn size(&self, bytes: u64) -> String {
        const UNITS: [&str; 4] = ["b", "kb", "mb", "gb"];
        let tenths = |unit: usize| (bytes.saturating_mul(10) + (1 << (10 * unit)) / 2) >> (10 * unit);
        let mut unit = 0;
        // «1024 КБ» не бывает: дотянуло округлением до следующей единицы — это уже она.
        while unit < 3 && tenths(unit) >= 10_235 {
            unit += 1;
        }
        let tenths = tenths(unit);
        let text = if unit == 0 {
            format!("{bytes}")
        } else if tenths >= 1000 || tenths % 10 == 0 {
            format!("{}", (tenths + 5) / 10)
        } else {
            format!("{}{}{}", tenths / 10, self.say("point"), tenths % 10)
        };
        format!("{text} {}", self.say(UNITS[unit]))
    }
    /// Взять язык из настроек. `false` — его ещё не выбирали.
    pub fn choose(&mut self, settings: &Settings) -> bool {
        let mark = settings.get("shell.language").unwrap_or_default();
        self.now = self.all.iter().position(|language| language.mark == mark).unwrap_or(0);
        !mark.is_empty()
    }
    pub fn mark(&self) -> &'static str {
        self.all[self.now].mark
    }
    pub fn say(&self, key: &str) -> &'static str {
        self.maybe(key).unwrap_or("?")
    }
    /// То же, но без таких слов — `None`.
    pub fn maybe(&self, key: &str) -> Option<&'static str> {
        find(self.all[self.now].words, key).or_else(|| find(self.all[0].words, key))
    }
}
pub fn find(words: &'static str, key: &str) -> Option<&'static str> {
    words.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix(' '))
}
