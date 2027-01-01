//! Имена файлов: имя из пути, папка из пути, порядок в списке.
use alloc::string::String;
use core::cmp::Ordering;

pub fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}
/// Папка, где лежит файл.
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("/", |(above, _)| if above.is_empty() { "/" } else { above })
}
/// Расширение без точки, как написано.
pub fn extension(path: &str) -> &str {
    name(path).rsplit_once('.').map_or("", |(_, tail)| tail)
}

/// Имена по порядку, как их расставил бы человек: «2» раньше «10». Большие и маленькие буквы здесь разные: сравнивать уже строчные.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let (Some(&one), Some(&other)) = (a.peek(), b.peek()) else { return a.peek().is_some().cmp(&b.peek().is_some()) };
        let order = if one.is_ascii_digit() && other.is_ascii_digit() {
            let number = |from: &mut core::iter::Peekable<core::str::Chars>| {
                let mut value = 0u64;
                while let Some(digit) = from.next_if(char::is_ascii_digit) {
                    value = value.saturating_mul(10).saturating_add(u64::from(digit as u32 - '0' as u32));
                }
                value
            };
            number(&mut a).cmp(&number(&mut b))
        } else {
            (a.next(), b.next());
            one.cmp(&other)
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// Исполнитель и название из имени файла: «01 - Beatles - Nowhere Man (2009 Remaster).flac». Нужны песням, у которых подписей внутри нет, — таких
/// больше всего среди WAV. Расширение и номер дорожки лишние, знак «_» — это пробел. `None` — имя устроено иначе.
pub fn of_song(path: &str) -> Option<(String, String)> {
    /// «Песня - копия.wav»: так Windows называет копию файла, исполнитель здесь ни при чём.
    const COPIES: [&str; 3] = ["копия", "copy", "copia"];
    let name = name(path).replace('_', " ");
    let name = match name.rsplit_once('.') {
        Some((stem, tail)) if (1..=4).contains(&tail.len()) && !tail.contains(' ') => stem,
        _ => &name,
    };
    let (artist, title) = unnumbered(name.trim()).split_once(" - ")?;
    let (artist, title) = (artist.trim(), title.trim());
    let copy = title.to_lowercase();
    let copy = COPIES.contains(&copy.split(" (").next().unwrap_or(""));
    (!artist.is_empty() && !title.is_empty() && !copy).then(|| (artist.into(), title.into()))
}
/// Имя без номера дорожки: «01 - », «01. », «1) », «01 ». Группа «10cc» и песня «99 Luftballons» номерами не считаются.
fn unnumbered(name: &str) -> &str {
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    let (number, rest) = name.split_at(digits);
    if !(1..=3).contains(&digits) {
        return name;
    }
    let after = [" - ", ". ", ") "].iter().find_map(|mark| rest.strip_prefix(mark));
    let after = after.or_else(|| rest.strip_prefix(' ').filter(|_| number.starts_with('0') && digits >= 2));
    after.map(str::trim_start).filter(|rest| !rest.is_empty()).unwrap_or(name)
}
