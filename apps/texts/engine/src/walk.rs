//! Прогулка по тексту: куда встаёт курсор, когда нажимают стрелки.
//!
//! Курсор ходит не по байтам и даже не по кодам Unicode, а по ВИДИМЫМ БУКВАМ. Буква «й» в некоторых файлах записана
//! двумя кодами: «и» и отдельная кратка над ней. Человек видит одну букву, поэтому и стрелка перешагивает её целиком, и
//! Delete стирает целиком. Полные правила — в приложении Unicode № 29; здесь — та их часть, что нужна письменностям,
//! которые программа умеет показывать: знаки, приставленные к букве, и пары суррогатов эмодзи с соединителем.

/// Приставленный знак: сам по себе не стоит, а дополняет букву слева от себя.
fn attached(sign: char) -> bool {
    matches!(sign, '\u{0300}'..='\u{036F}' | '\u{0483}'..='\u{0489}' | '\u{0591}'..='\u{05BD}' | '\u{064B}'..='\u{065F}'
        | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE00}'..='\u{FE0F}' | '\u{FE20}'..='\u{FE2F}' | '\u{200D}'
        | '\u{1F3FB}'..='\u{1F3FF}')
}
/// Место после буквы, которая начинается в `at`. В конце текста — сам конец.
pub fn next(text: &str, at: usize) -> usize {
    let mut signs = text[at..].char_indices();
    signs.next();
    signs.find(|(_, sign)| !attached(*sign)).map_or(text.len(), |(step, _)| at + step)
}
/// Место перед буквой, которая кончается в `at`. В начале текста — ноль.
pub fn back(text: &str, at: usize) -> usize {
    text[..at].char_indices().rev().find(|(_, sign)| !attached(*sign)).map_or(0, |(place, _)| place)
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Word,
    Space,
    Other,
}
fn kind(sign: char) -> Kind {
    if sign.is_alphanumeric() || sign == '_' || attached(sign) {
        Kind::Word
    } else if sign.is_whitespace() {
        Kind::Space
    } else {
        Kind::Other
    }
}
/// Ctrl + →: начало следующего слова.
pub fn next_word(text: &str, at: usize) -> usize {
    let mut signs = text[at..].char_indices().peekable();
    let Some(first) = signs.peek().map(|(_, sign)| kind(*sign)) else { return at };
    while signs.next_if(|(_, sign)| kind(*sign) == first && first != Kind::Space).is_some() {}
    while signs.next_if(|(_, sign)| kind(*sign) == Kind::Space).is_some() {}
    signs.peek().map_or(text.len(), |(step, _)| at + step)
}
/// Ctrl + ←: начало слова, в котором или сразу за которым стоит курсор.
pub fn back_word(text: &str, at: usize) -> usize {
    let mut place = at;
    let mut signs = text[..at].char_indices().rev().peekable();
    while signs.next_if(|(_, sign)| kind(*sign) == Kind::Space).is_some() {}
    let Some(first) = signs.peek().map(|(_, sign)| kind(*sign)) else { return 0 };
    while let Some((step, _)) = signs.next_if(|(_, sign)| kind(*sign) == first) {
        place = step;
    }
    place
}
/// Слово, в которое попало место `at`: его начало и конец. Так выделяет двойной щелчок.
pub fn word_at(text: &str, at: usize) -> (usize, usize) {
    // Щелчок за последней буквой слова — всё ещё это слово.
    let here = text[at..].chars().next().map(kind);
    let before = text[..at].chars().next_back().map(kind);
    let wanted = match (before, here) {
        (_, Some(Kind::Word)) => Kind::Word,
        (Some(Kind::Word), _) => Kind::Word,
        (_, Some(kind)) => kind,
        (Some(kind), None) => kind,
        (None, None) => return (at, at),
    };
    let from = text[..at].char_indices().rev().take_while(|(_, sign)| kind(*sign) == wanted).last().map_or(at, |(place, _)| place);
    let to = text[at..].char_indices().find(|(_, sign)| kind(*sign) != wanted).map_or(text.len(), |(step, _)| at + step);
    (from, to)
}
/// Сколько слов в тексте: слово — кусок из букв и цифр; дефис и апостроф внутри его не рвут.
pub fn words(text: &str) -> usize {
    text.split(char::is_whitespace).filter(|piece| piece.chars().any(char::is_alphanumeric)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_with_marks() {
        let text = "аи\u{0306}б"; // «й» из двух кодов
        assert_eq!((next(text, 0), next(text, 2), next(text, 6), next(text, 8)), (2, 6, 8, 8));
        assert_eq!((back(text, 8), back(text, 6), back(text, 2), back(text, 0)), (6, 2, 0, 0));
    }
    #[test]
    fn by_words() {
        let text = "Раз, два  три";
        let stops: Vec<usize> = core::iter::successors(Some(0), |at| Some(next_word(text, *at)).filter(|to| to != at)).collect();
        assert_eq!(stops.iter().map(|at| &text[*at..]).collect::<Vec<_>>(), ["Раз, два  три", ", два  три", "два  три", "три", ""]);
        let back: Vec<usize> = core::iter::successors(Some(text.len()), |at| Some(back_word(text, *at)).filter(|to| to != at)).collect();
        assert_eq!(back.iter().map(|at| &text[*at..]).collect::<Vec<_>>(), ["", "три", "два  три", ", два  три", "Раз, два  три"]);
        assert_eq!((next_word("", 0), back_word("", 0), back_word("  ", 2)), (0, 0, 0));
    }
    #[test]
    fn double_click() {
        let text = "Раз, два";
        assert_eq!((word_at(text, 0), word_at(text, 2), word_at(text, 6)), ((0, 6), (0, 6), (0, 6)));
        assert_eq!((word_at(text, 7), word_at(text, 10), word_at("", 0)), ((7, 8), (8, 14), (0, 0)));
    }
    #[test]
    fn counting() {
        assert_eq!((words("Раз, два — три"), words("по-русски it's"), words("  — … ")), (3, 2, 0));
    }
}
