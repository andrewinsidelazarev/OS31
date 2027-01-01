//! Простой текст (.txt): байты файла ↔ строка.
//!
//! В файле TXT нет ничего, кроме букв, и нигде не сказано, какими байтами они записаны. Русский текст встречается в
//! четырёх записях (КОДИРОВКАХ):
//!
//! | Кодировка | Откуда | Буква занимает |
//! |---|---|---|
//! | UTF-8 | всё современное; основная | 1 байт латиница, 2 байта кириллица |
//! | Windows-1251 | старые файлы Windows | 1 байт |
//! | DOS 866 | MS-DOS, много текстов для ZX Spectrum | 1 байт |
//! | KOI8-R | Unix, старая почта | 1 байт |
//!
//! Ещё бывает UTF-16 — «Юникод» старого Блокнота Windows: два байта на букву и метка в начале файла.
//!
//! КАК УГАДЫВАЕМ (`guess`). Метка в начале файла решает всё сразу. Нет метки — проверяем, не UTF-8 ли это: у него
//! строгие правила, и случайный русский текст в другой кодировке под них не подходит. Если нет — читаем начало файла
//! каждой из трёх однобайтных кодировок и смотрим, где получилось больше похоже на русский язык: частые строчные буквы
//! дают очки, рамки и значки отнимают, а ещё отнимает «пЕРЕВЁРНУТЫЙ рЕГИСТР» — так выглядит KOI8-R, прочитанный как
//! Windows-1251, и наоборот.
//!
//! Концы строк тоже бывают разные: `\r\n` (Windows, DOS), `\n` (Unix), `\r` (старый Mac). В памяти строка всегда
//! кончается одним `\n`, а при записи возвращается то, что было в файле.

use crate::codepages::{CP1251, CP866, KOI8R};
use alloc::{string::String, vec::Vec};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    Utf8,
    Cp1251,
    Cp866,
    Koi8r,
    /// UTF-16, младший байт первым: «Юникод» Блокнота.
    Utf16Le,
    /// UTF-16, старший байт первым.
    Utf16Be,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ends {
    /// `\r\n`: Windows и DOS.
    CrLf,
    /// `\n`: Unix.
    Lf,
    /// `\r`: старый Mac.
    Cr,
}

/// Прочитанный текст и всё, что нужно, чтобы записать его обратно таким же.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Plain {
    /// Строки разделены знаком `\n`.
    pub text: String,
    pub encoding: Encoding,
    /// В начале файла стояла метка кодировки (BOM).
    pub mark: bool,
    pub ends: Ends,
}

/// Знак, которым заменяют байты, не ставшие буквой.
const UNKNOWN: char = '\u{FFFD}';
/// Столько байтов начала файла хватает, чтобы узнать кодировку.
const SAMPLE: usize = 65536;

fn table(encoding: Encoding) -> Option<&'static [u16; 128]> {
    match encoding {
        Encoding::Cp1251 => Some(&CP1251),
        Encoding::Cp866 => Some(&CP866),
        Encoding::Koi8r => Some(&KOI8R),
        _ => None,
    }
}

/// Русские буквы от самой частой к самой редкой и «цена» каждой. Цена — логарифм того, во сколько раз буква
/// встречается чаще (плюс) или реже (минус), чем встречалась бы при равных шансах у всех букв. Сумма таких цен по
/// тексту тем больше, чем больше он похож на русский: это обычная оценка правдоподобия.
const COMMON: &str = "оеаинтсрвлкмдпуяыьгзбчйхжшюцщэфъё";
const WORTH: [i32; 33] = [13, 10, 10, 9, 8, 7, 6, 4, 4, 4, 1, 1, 0, -1, -1, -4, -5, -6, -6, -6, -6, -7, -9, -11, -12, -14, -16, -18, -21, -22, -25, -43, -10];
/// Строчных букв в тексте много больше, чем прописных: строчная получает добавку.
const SMALL: i32 = 6;

/// Что за знак стоит за старшим байтом.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Small,
    Capital,
    /// Чёрточка рамки DOS: ═ ║ ╔.
    Frame,
    Other,
}

/// Насколько текст, прочитанный этой кодировкой, похож на русский. `frames` — в ней бывают рамки из чёрточек (DOS).
fn score(bytes: &[u8], page: &[u16; 128], frames: bool) -> i32 {
    // Цену каждого старшего байта считаем один раз, а не на каждой букве файла.
    let mut worth = [0i32; 128];
    let mut kind = [Kind::Other; 128];
    // 1 — гласная, 2 — согласная; мягкий и твёрдый знаки — ни то ни другое.
    let mut sound = [0u8; 128];
    for (byte, &code) in page.iter().enumerate() {
        let sign = char::from_u32(u32::from(code)).unwrap_or(UNKNOWN);
        let small = sign.to_lowercase().next().unwrap_or(sign);
        if COMMON.contains(small) && !matches!(small, 'ь' | 'ъ') {
            sound[byte] = if "аеёиоуыэюя".contains(small) { 1 } else { 2 };
        }
        (worth[byte], kind[byte]) = match COMMON.chars().position(|common| common == small) {
            Some(place) if sign == small => (WORTH[place] + SMALL, Kind::Small),
            Some(place) => (WORTH[place], Kind::Capital),
            None if sign == UNKNOWN => (-40, Kind::Other),
            None if ('\u{2500}'..='\u{259F}').contains(&sign) => (if frames { 0 } else { -12 }, Kind::Frame),
            None if matches!(sign, '«' | '»' | '—' | '–' | '№' | '…' | '„' | '“' | '”' | '\u{A0}') => (0, Kind::Other),
            None => (-12, Kind::Other),
        };
    }
    // `alike` — сколько гласных или согласных идёт подряд и каких именно.
    let (mut total, mut before, mut run, mut alike) = (0, 0u8, 0, (0u8, 0));
    for &byte in bytes {
        run = if byte == before { run + 1 } else { 0 };
        let last = if before >= 128 { kind[usize::from(before - 128)] } else { Kind::Other };
        before = byte;
        if byte < 128 {
            alike = (0, 0);
            continue;
        }
        let at = usize::from(byte - 128);
        total += worth[at];
        // В русском слове гласные и согласные чередуются: пять согласных или три гласные подряд — редкость («встреч» —
        // уже предел). В тексте, прочитанном не той кодировкой, буквы переставлены, и такие кучи идут сплошь.
        alike = if sound[at] == alike.0 { (alike.0, alike.1 + 1) } else { (sound[at], 1) };
        if (alike.0 == 2 && alike.1 >= 5) || (alike.0 == 1 && alike.1 >= 3) {
            total -= 20;
        }
        match kind[at] {
            // Прописная сразу за строчной внутри слова: «пРИВЕТ». В настоящем тексте так почти не бывает.
            Kind::Capital if last == Kind::Small => total -= 30,
            // Одна буква три раза подряд и больше — это не слово, а рамка, прочитанная не той кодировкой.
            Kind::Small | Kind::Capital if run >= 2 => total -= 20,
            // Рамку рисуют одинаковыми чёрточками подряд. Разные чёрточки вперемешку — это буквы другой кодировки.
            Kind::Frame if frames => total += if run >= 1 { 3 } else { -4 },
            _ => {}
        }
    }
    total
}

/// В какой кодировке записан файл.
pub fn guess(bytes: &[u8]) -> Encoding {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Encoding::Utf8;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Encoding::Utf16Le;
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Encoding::Utf16Be;
    }
    let sample = &bytes[..bytes.len().min(SAMPLE)];
    // Образец мог обрезать последнюю букву UTF-8 пополам: это не ошибка.
    match core::str::from_utf8(sample) {
        Ok(_) => return Encoding::Utf8,
        Err(wrong) if wrong.error_len().is_none() && sample.len() < bytes.len() => return Encoding::Utf8,
        Err(_) => {}
    }
    // При равном счёте — Windows-1251: она стоит первой, а `max_by_key` из равных берёт последнего, поэтому идём с конца.
    [Encoding::Koi8r, Encoding::Cp866, Encoding::Cp1251]
        .into_iter()
        .max_by_key(|&encoding| table(encoding).map_or(i32::MIN, |page| score(sample, page, encoding == Encoding::Cp866)))
        .unwrap_or(Encoding::Cp1251)
}

/// Собирает текст, делая концы строк одинаковыми, и запоминает, какими они были.
struct Lines {
    text: String,
    after_return: bool,
    ends: Option<Ends>,
}
impl Lines {
    fn push(&mut self, sign: char) {
        // Каким был первый конец строки в файле, таким и считаем весь файл. Одинокий `\r` узнаётся по следующему знаку.
        if self.after_return && sign != '\n' {
            self.ends.get_or_insert(Ends::Cr);
        }
        match sign {
            '\r' => self.text.push('\n'),
            '\n' if self.after_return => {
                self.ends.get_or_insert(Ends::CrLf);
            }
            '\n' => {
                self.text.push('\n');
                self.ends.get_or_insert(Ends::Lf);
            }
            '\0' => self.text.push(UNKNOWN), // нулевого знака в тексте не бывает
            sign => self.text.push(sign),
        }
        self.after_return = sign == '\r';
    }
    /// Какими были концы строк. Файл без единого перевода строки — как принято в Windows и DOS.
    fn ends(&self) -> Ends {
        self.ends.unwrap_or(if self.after_return { Ends::Cr } else { Ends::CrLf })
    }
}

/// Прочитать текст. `encoding` — в какой кодировке; `None` — угадать.
pub fn decode(bytes: &[u8], encoding: Option<Encoding>) -> Plain {
    let encoding = encoding.unwrap_or_else(|| guess(bytes));
    let mut lines = Lines { text: String::with_capacity(bytes.len()), after_return: false, ends: None };
    let mut mark = false;
    match encoding {
        Encoding::Utf8 => {
            mark = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
            let mut rest = &bytes[if mark { 3 } else { 0 }..];
            // Испорченные байты не выбрасываем молча: на их месте — знак вопроса в ромбе.
            loop {
                match core::str::from_utf8(rest) {
                    Ok(text) => {
                        text.chars().for_each(|sign| lines.push(sign));
                        break;
                    }
                    Err(wrong) => {
                        let (good, bad) = rest.split_at(wrong.valid_up_to());
                        core::str::from_utf8(good).unwrap_or("").chars().for_each(|sign| lines.push(sign));
                        lines.push(UNKNOWN);
                        rest = &bad[wrong.error_len().unwrap_or(bad.len())..];
                    }
                }
            }
        }
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let little = encoding == Encoding::Utf16Le;
            mark = bytes.starts_with(if little { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] });
            let units = bytes[if mark { 2 } else { 0 }..].chunks_exact(2).map(|pair| if little { u16::from_le_bytes([pair[0], pair[1]]) } else { u16::from_be_bytes([pair[0], pair[1]]) });
            char::decode_utf16(units).for_each(|sign| lines.push(sign.unwrap_or(UNKNOWN)));
        }
        Encoding::Cp1251 | Encoding::Cp866 | Encoding::Koi8r => {
            let page = table(encoding).unwrap_or(&CP1251);
            for &byte in bytes {
                lines.push(if byte < 128 { byte as char } else { char::from_u32(u32::from(page[usize::from(byte - 128)])).unwrap_or(UNKNOWN) });
            }
        }
    }
    let ends = lines.ends();
    Plain { text: lines.text, encoding, mark, ends }
}

/// Записать текст байтами. Второе число — сколько знаков в эту кодировку не поместилось: вместо них стоит `?`.
pub fn encode(text: &str, encoding: Encoding, mark: bool, ends: Ends) -> (Vec<u8>, usize) {
    let mut out = Vec::with_capacity(text.len() + text.len() / 16);
    let mut lost = 0;
    let end: &[u8] = match ends {
        Ends::CrLf => b"\r\n",
        Ends::Lf => b"\n",
        Ends::Cr => b"\r",
    };
    // Обратная таблица: по знаку — байт. Кириллица лежит в Unicode одним куском в 256 знаков; остальное ищем перебором.
    let page = table(encoding);
    let mut cyrillic = [0u8; 256];
    if let Some(page) = page {
        for (byte, &code) in page.iter().enumerate() {
            if (0x400..0x500).contains(&code) {
                cyrillic[usize::from(code - 0x400)] = byte as u8 + 128;
            }
        }
    }
    match encoding {
        Encoding::Utf8 if mark => out.extend_from_slice(&[0xEF, 0xBB, 0xBF]),
        Encoding::Utf16Le if mark => out.extend_from_slice(&[0xFF, 0xFE]),
        Encoding::Utf16Be if mark => out.extend_from_slice(&[0xFE, 0xFF]),
        _ => {}
    }
    let mut units = [0u16; 2];
    for sign in text.chars() {
        let line_end = sign == '\n';
        match encoding {
            Encoding::Utf8 if line_end => out.extend_from_slice(end),
            Encoding::Utf8 => out.extend_from_slice(sign.encode_utf8(&mut [0; 4]).as_bytes()),
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let little = encoding == Encoding::Utf16Le;
                let mut put = |unit: u16| out.extend_from_slice(&if little { unit.to_le_bytes() } else { unit.to_be_bytes() });
                if line_end {
                    end.iter().for_each(|&byte| put(u16::from(byte)));
                } else {
                    sign.encode_utf16(&mut units).iter().for_each(|&unit| put(unit));
                }
            }
            Encoding::Cp1251 | Encoding::Cp866 | Encoding::Koi8r => {
                let code = sign as u32;
                let byte = match code {
                    _ if line_end => {
                        out.extend_from_slice(end);
                        continue;
                    }
                    0..128 => Some(code as u8),
                    0x400..0x500 => Some(cyrillic[(code - 0x400) as usize]).filter(|byte| *byte != 0),
                    _ => page.and_then(|page| page.iter().position(|&known| u32::from(known) == code)).map(|at| at as u8 + 128),
                };
                out.push(byte.unwrap_or_else(|| {
                    lost += 1;
                    b'?'
                }));
            }
        }
    }
    (out, lost)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "Съешь же ещё этих мягких французских булок, да выпей чаю.\nВторая строка — «в кавычках», № 5.\n";

    #[test]
    fn round_trip() {
        for encoding in [Encoding::Utf8, Encoding::Cp1251, Encoding::Cp866, Encoding::Koi8r, Encoding::Utf16Le, Encoding::Utf16Be] {
            for ends in [Ends::CrLf, Ends::Lf, Ends::Cr] {
                let mark = matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be);
                // Тире и кавычек-«ёлочек» в DOS 866 и KOI8-R нет: для них берём текст попроще.
                let text = if matches!(encoding, Encoding::Cp866 | Encoding::Koi8r) { SAMPLE.replace(['—', '«', '»', '№'], "-") } else { SAMPLE.into() };
                let (bytes, lost) = encode(&text, encoding, mark, ends);
                assert_eq!(lost, 0, "{encoding:?}");
                let back = decode(&bytes, None);
                assert_eq!((back.text.as_str(), back.encoding, back.mark, back.ends), (text.as_str(), encoding, mark, ends), "{encoding:?} {ends:?}");
            }
        }
    }
    #[test]
    fn short_and_mixed() {
        // Одного слова обычно хватает. Предел способа — две-три буквы или одно слово сплошь прописными: KOI8-R и
        // Windows-1251 отличаются перестановкой букв и регистром, и на таком коротком куске статистике не за что
        // зацепиться. Тогда кодировку выбирает человек — в строке состояния программы.
        for word in ["Привет", "ZX Spectrum: ВНИМАНИЕ! ПЕРЕД ЗАПУСКОМ ПРОЧТИТЕ ИНСТРУКЦИЮ", "файл", "Ёжик в тумане"] {
            for encoding in [Encoding::Cp1251, Encoding::Cp866, Encoding::Koi8r] {
                let (bytes, _) = encode(word, encoding, false, Ends::Lf);
                assert_eq!(guess(&bytes), encoding, "{word}");
            }
        }
        assert_eq!(guess(b"plain ASCII only"), Encoding::Utf8);
        assert_eq!(guess(b""), Encoding::Utf8);
    }
    #[test]
    fn dos_frames() {
        // Рамка из чёрточек DOS вокруг русского слова: это DOS 866, а не Windows.
        let text = "╔═══════╗\n║ Меню  ║\n╚═══════╝\n";
        let (bytes, lost) = encode(text, Encoding::Cp866, false, Ends::CrLf);
        assert_eq!(lost, 0);
        let back = decode(&bytes, None);
        assert_eq!((back.encoding, back.text.as_str()), (Encoding::Cp866, text));
    }
    #[test]
    fn what_does_not_fit() {
        let (bytes, lost) = encode("цена 5 € — «дёшево» ☺", Encoding::Cp866, false, Ends::Lf);
        assert_eq!(lost, 5); // €, —, «, », ☺
        assert_eq!(decode(&bytes, Some(Encoding::Cp866)).text, "цена 5 ? ? ?дёшево? ?");
    }
    #[test]
    fn broken_utf8() {
        let back = decode(b"ab\xFFcd\xD0", Some(Encoding::Utf8));
        assert_eq!(back.text, "ab\u{FFFD}cd\u{FFFD}");
        let with_mark = decode(b"\xEF\xBB\xBFtext\r\n", None);
        assert_eq!((with_mark.text.as_str(), with_mark.mark, with_mark.ends), ("text\n", true, Ends::CrLf));
    }
}
