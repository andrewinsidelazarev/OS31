//! Слова программы на языке, который человек выбрал в настройках (`shell.language`).
//!
//! Язык — один текстовый файл рядом с программой: в строке ключ, пробел и слова. Нет строки в нём — берётся английская: новый
//! язык можно добавлять по частям. Решётка в начале строки — пояснение.
use crate::settings::Settings;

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
