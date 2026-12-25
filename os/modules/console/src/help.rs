//! Помощь тому, кто видит консоль впервые: справка, F1, Tab, опечатки.
use crate::{COMMANDS, line::Console, say, time};
use os::{
    Result,
    alloc::{format, string::String, vec, vec::Vec},
};

fn first(text: &str) -> &str {
    text.split(' ').next().unwrap_or("")
}
/// Первые слова одинаковы; большие и малые буквы — тоже.
pub fn same(a: &str, b: &str) -> bool {
    first(a).eq_ignore_ascii_case(first(b))
}

// ---- Опечатки ----

/// Сколько букв надо исправить, чтобы из одного слова вышло другое: пропущена, лишняя, не та, две соседние переставлены.
fn typos(a: &str, b: &str) -> usize {
    let letters = |text: &str| first(text).to_ascii_lowercase().chars().collect::<Vec<_>>();
    let (a, b) = (letters(a), letters(b));
    // rows[i][j] — то же для первых i букв одного и j букв другого.
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            rows[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let mut best = rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
                best = best.min(rows[i - 1][j] + 1).min(rows[i][j - 1] + 1);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] { best.min(rows[i - 2][j - 2] + 1) } else { best }
            };
        }
    }
    rows[a.len()][b.len()]
}
pub fn unknown(c: &mut Console, line: &str) {
    let word = first(line);
    let most = if word.chars().count() > 4 { 2 } else { 1 }; // в коротком слове две ошибки — это уже другое слово
    let known = COMMANDS.iter().filter(|command| command.action.is_some() && !command.about.is_empty()).map(|command| first(command.name));
    let nearest = known.map(|name| (typos(word, name), name)).filter(|(wrong, _)| *wrong <= most).min_by_key(|(wrong, _)| *wrong);
    match nearest {
        Some((_, name)) => say!(c, "There is no command \"{word}\". Did you mean: {name}?\n"),
        None => say!(c, "There is no command \"{word}\". All commands: help\n"),
    }
}

// ---- Справка ----

pub fn help(c: &mut Console, rest: &str) -> Result {
    if !rest.is_empty() {
        if !about(c, rest) {
            unknown(c, rest);
        }
        return Ok(());
    }
    for command in COMMANDS.iter().filter(|command| command.action.is_some() && !command.about.is_empty()) {
        say!(c, "{:<16}  {}\n", command.name, command.about);
    }
    Ok(say!(c, "More about one of them: help wifi. Tab finishes a word for you, Up brings back\nthe previous command.\n"))
}
/// Всё об одной команде. `false` — нет такой.
fn about(c: &mut Console, word: &str) -> bool {
    let mut found = false;
    for command in COMMANDS.iter().filter(|command| !command.about.is_empty() && same(command.name, word)) {
        say!(c, "{:<27}  {}\n", command.name, command.about);
        found = true;
    }
    found
}
/// F1: набрано слово — о нём, иначе весь список.
pub fn about_typed(c: &mut Console, typed: &str) {
    let typed = typed.trim_start();
    if typed.is_empty() || !about(c, typed) {
        let _ = help(c, "");
    }
}

// ---- Tab ----

/// Всё, что начинается с набранного. Примеров здесь нет: их человек заменяет своим. Города подсказывает служба часов.
fn variants(typed: &str) -> Vec<String> {
    const ZONE: &str = "time zone ";
    let start = |text: &str| text.get(..typed.len()).is_some_and(|start| start.eq_ignore_ascii_case(typed));
    if typed.get(..ZONE.len()).is_some_and(|start| start.eq_ignore_ascii_case(ZONE)) {
        return time::cities().iter().map(|city| format!("{ZONE}{city}")).filter(|text| start(text)).collect();
    }
    // Слово из больших букв или число придумывает сам человек.
    let ready = |text: &str| text[typed.len()..].starts_with(|next: char| !next.is_ascii_uppercase() && !next.is_ascii_digit());
    let known = COMMANDS.iter().filter(|command| !command.about.is_empty() && !command.about.starts_with("for example"));
    known.map(|command| command.name).filter(|name| start(name) && ready(name)).map(String::from).collect()
}
/// Дописать набранное: столько, сколько у подходящих одинаково, но не дальше конца слова. `None` — дописать нечего, показан список, и строку
/// надо показать снова.
pub fn complete(c: &mut Console, typed: &str) -> Option<String> {
    if typed.is_empty() {
        say!(c, "\n");
        let _ = help(c, "");
        return None;
    }
    let found = variants(typed);
    let end = |text: &str| text[typed.len()..].find(' ').map_or(text.len(), |at| typed.len() + at);
    let mut words: Vec<&str> = found.iter().map(|text| &text[..end(text)]).collect();
    words.dedup();
    let Some(word) = words.first() else { return Some(String::new()) };
    // Сколько букв у всех одинаково.
    let common = words.iter().fold(word.len(), |common, other| {
        let equal = word.char_indices().zip(other.chars()).take_while(|((_, a), b)| a == b).last();
        common.min(equal.map_or(0, |((at, letter), _)| at + letter.len_utf8()))
    });
    let mut add = String::from(word.get(typed.len()..common).unwrap_or(""));
    if words.len() == 1 && found.iter().any(|text| text.len() > word.len()) {
        add.push(' '); // за словом бывает ещё что-то
    }
    if words.len() == 1 || !add.is_empty() {
        return Some(add);
    }
    let mut line = String::from("\n");
    for word in words {
        if line.len() > 1 {
            line.push_str(if line.len() + word.len() + 3 > 80 { "\n" } else { "   " });
            if line.ends_with('\n') {
                c.print(&line);
                line.clear();
            }
        }
        line.push_str(word);
    }
    line.push('\n');
    c.print(&line);
    None
}
